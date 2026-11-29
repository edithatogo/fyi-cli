//! Requester-side web journeys for the pinned stock Alaveteli application.
//!
//! Sessions and confirmation material stay in memory. Live writes are disabled
//! until the caller explicitly enables them and authorizes the particular action.

use super::{header, RequestBuilder, StatusCode, SyncClient, Url};
use crate::agent_runtime::{ClientIdentity, GuardrailConfig};
use crate::provenance::sha256_hex;
use reqwest::cookie::{CookieStore, Jar};
use scraper::{Html, Selector};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zeroize::Zeroize;

const HTML_LIMIT: u64 = 2 * 1024 * 1024;
const ATTACHMENT_LIMIT: u64 = 16 * 1024 * 1024;
const AUTHENTICATOR_PATH: &str = "/profile/sign_in/two_factor";
const CAPTCHA_FIELDS: &str =
    ".g-recaptcha, [data-sitekey], input[name*=captcha], iframe[src*=recaptcha]";
type R<T> = std::result::Result<T, RequesterError>;

/// Fixed, non-sensitive requester failures; server bodies and credentials are omitted.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RequesterError {
    #[error("requester writes are disabled")]
    Disabled,
    #[error("explicit authorization is required")]
    AuthorizationRequired,
    #[error("an authenticated requester session is required")]
    SessionRequired,
    #[error("an authenticator code is required")]
    AuthenticatorRequired,
    #[error("the source requires an unsupported user-mediated challenge")]
    ChallengeRequired,
    #[error("the source rejected or did not confirm the operation")]
    Rejected,
    #[error("this action was already attempted in the requester journal")]
    DuplicateAttempt,
    #[error("the private requester write journal is unavailable")]
    WriteJournalUnavailable,
    #[error("the source returned an unexpected or unsafe response")]
    InvalidResponse,
    #[error("the source exchange failed or was incomplete")]
    Transport,
}

struct Form {
    action: String,
    hidden: BTreeMap<String, String>,
}

impl Drop for Form {
    fn drop(&mut self) {
        for value in self.hidden.values_mut() {
            value.zeroize();
        }
    }
}

fn parse_form(html: &str, id: &str) -> R<Form> {
    parse_selected_form(html, &format!(r#"form[id="{id}"]"#), "input[name*=otp]")
}

fn parse_selected_form(html: &str, selector: &str, unsupported_otp: &str) -> R<Form> {
    let document = Html::parse_document(html);
    let forms = Selector::parse(selector).map_err(|_| RequesterError::InvalidResponse)?;
    let hidden =
        Selector::parse("input[type=hidden][name]").map_err(|_| RequesterError::InvalidResponse)?;
    let challenges = Selector::parse(&format!("{CAPTCHA_FIELDS}, {unsupported_otp}"))
        .map_err(|_| RequesterError::InvalidResponse)?;
    let mut matches = document.select(&forms);
    let form = matches.next().ok_or(RequesterError::InvalidResponse)?;
    if matches.next().is_some() {
        return Err(RequesterError::InvalidResponse);
    }
    if form.select(&challenges).next().is_some() {
        return Err(RequesterError::ChallengeRequired);
    }
    let action = form
        .value()
        .attr("action")
        .ok_or(RequesterError::InvalidResponse)?
        .to_owned();
    let mut values = BTreeMap::new();
    for input in form.select(&hidden) {
        let name = input
            .value()
            .attr("name")
            .ok_or(RequesterError::InvalidResponse)?;
        let value = input.value().attr("value").unwrap_or("");
        if values.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(RequesterError::InvalidResponse);
        }
    }
    Ok(Form {
        action,
        hidden: values,
    })
}

fn has_element(html: &str, selector: &str) -> bool {
    Selector::parse(selector).ok().is_some_and(|selector| {
        Html::parse_document(html)
            .select(&selector)
            .next()
            .is_some()
    })
}

fn has_text(html: &str, selector: &str, expected: &str) -> bool {
    Selector::parse(selector).ok().is_some_and(|selector| {
        Html::parse_document(html).select(&selector).any(|node| {
            node.text()
                .collect::<Vec<_>>()
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                == expected
        })
    })
}

pub(super) fn local_url(base: &Url, value: &str) -> R<Url> {
    let lower = value.to_ascii_lowercase();
    if value.is_empty()
        || value.len() > 4096
        || value.chars().any(char::is_control)
        || value.contains('\\')
        || lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || value.split(['/', '?', '#']).any(|segment| segment == "..")
    {
        return Err(RequesterError::InvalidResponse);
    }
    let url = base
        .join(value)
        .map_err(|_| RequesterError::InvalidResponse)?;
    if url.origin() != base.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(RequesterError::InvalidResponse);
    }
    Ok(url)
}

fn hidden<'a>(form: &'a Form, name: &str) -> R<&'a str> {
    form.hidden
        .get(name)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
        .ok_or(RequesterError::InvalidResponse)
}

struct Page {
    status: StatusCode,
    headers: reqwest::header::HeaderMap,
    body: Vec<u8>,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.body.zeroize();
    }
}

impl Page {
    fn html(&self) -> R<&str> {
        std::str::from_utf8(&self.body).map_err(|_| RequesterError::InvalidResponse)
    }
}

#[derive(PartialEq, Eq)]
enum SessionState {
    SignedOut,
    AuthenticatorPending,
    Authenticated,
}

/// A single in-memory, same-origin requester session.
///
/// This is not an authority API client. Passwords, cookies, CSRF values and
/// confirmation links must not be logged or placed in command-line arguments.
pub struct RequesterClient {
    source: SyncClient,
    cookies: Arc<Jar>,
    state: SessionState,
    write_journal: Option<PathBuf>,
}

/// A reviewed new-request draft bound to the source's preview form.
pub struct PreparedRequesterRequest {
    action: String,
    csrf: String,
    body_id: String,
    title: String,
    body: String,
}

impl Drop for PreparedRequesterRequest {
    fn drop(&mut self) {
        self.csrf.zeroize();
        self.title.zeroize();
        self.body.zeroize();
    }
}

/// A reviewed follow-up bound to its request and preview form.
pub struct PreparedRequesterFollowup {
    action: String,
    csrf: String,
    slug: String,
    incoming_id: i64,
    body: String,
}

impl Drop for PreparedRequesterFollowup {
    fn drop(&mut self) {
        self.csrf.zeroize();
        self.body.zeroize();
    }
}

/// A request path returned by the pinned source after a successful submission.
pub struct RequesterRequest {
    pub slug: String,
    pub delivery: RequesterDelivery,
}

/// Whether the source displayed its post-send success notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequesterDelivery {
    SourceReportedSent,
    Unconfirmed,
}

/// A source attachment discovered in a request's correspondence.
pub struct RequesterAttachment {
    pub incoming_id: i64,
    path: String,
}

/// Parsed correspondence and attachment references for one request.
pub struct RequesterThread {
    pub correspondence: Vec<String>,
    pub attachments: Vec<RequesterAttachment>,
}

pub(super) fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 128
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn valid_followup_query(url: &Url, incoming_id: i64, include_request_id: bool) -> bool {
    let mut pairs = BTreeMap::new();
    for (key, value) in url.query_pairs() {
        if pairs.insert(key.into_owned(), value.into_owned()).is_some() {
            return false;
        }
    }
    if pairs
        .get("incoming_message_id")
        .and_then(|value| value.parse::<i64>().ok())
        != Some(incoming_id)
    {
        return false;
    }
    if include_request_id {
        pairs.len() == 2
            && pairs
                .get("request_id")
                .and_then(|value| value.parse::<i64>().ok())
                .is_some_and(|id| id > 0)
    } else {
        pairs.len() == 1
    }
}

impl RequesterClient {
    /// Construct a read-only, redirect-free stock requester client.
    pub fn new(base_url: &str) -> R<Self> {
        let identity =
            ClientIdentity::default_identity(None).map_err(|_| RequesterError::InvalidResponse)?;
        let config = GuardrailConfig {
            max_requests: 256,
            max_response_bytes: 64 * 1024 * 1024,
            max_concurrency: 1,
            ..GuardrailConfig::default()
        };
        let source = SyncClient::with_guardrails(base_url, &identity, config)
            .map_err(|_| RequesterError::InvalidResponse)?;
        Ok(Self {
            source,
            cookies: Arc::new(Jar::default()),
            state: SessionState::SignedOut,
            write_journal: None,
        })
    }

    /// Enable writes with a trusted private directory shared by this operator's sessions.
    pub fn enable_writes(&mut self, journal: &Path) -> R<()> {
        self.write_journal = None;
        let mut directory = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directory.mode(0o700);
        }
        match directory.create(journal) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(RequesterError::WriteJournalUnavailable),
        }
        let metadata =
            fs::symlink_metadata(journal).map_err(|_| RequesterError::WriteJournalUnavailable)?;
        if !metadata.is_dir() {
            return Err(RequesterError::WriteJournalUnavailable);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(RequesterError::WriteJournalUnavailable);
            }
        }
        self.write_journal =
            Some(fs::canonicalize(journal).map_err(|_| RequesterError::WriteJournalUnavailable)?);
        Ok(())
    }

    #[cfg(feature = "sdk-regression-fixture")]
    #[doc(hidden)]
    pub fn with_sdk_fixture_transport<F, Fut>(mut self, transport: F) -> Self
    where
        F: Fn(reqwest::Request) -> Fut + Send + Sync + 'static,
        Fut:
            std::future::Future<Output = anyhow::Result<(reqwest::Response, Url)>> + Send + 'static,
    {
        self.source = self.source.with_sdk_fixture_transport(transport);
        self
    }

    fn authorize(&self, approved: bool) -> R<()> {
        if self.write_journal.is_none() {
            return Err(RequesterError::Disabled);
        }
        if !approved {
            return Err(RequesterError::AuthorizationRequired);
        }
        Ok(())
    }

    fn reserve(&self, action: &str, fields: &[&str]) -> R<()> {
        let journal = self
            .write_journal
            .as_ref()
            .ok_or(RequesterError::Disabled)?;
        let origin = self.source.base_url.origin().ascii_serialization();
        let mut bytes = format!("fyi-requester-v1:{action}").into_bytes();
        for value in std::iter::once(origin.as_str()).chain(fields.iter().copied()) {
            bytes.extend_from_slice(&(value.len() as u64).to_be_bytes());
            bytes.extend_from_slice(value.as_bytes());
        }
        let fingerprint = sha256_hex(&bytes);
        bytes.zeroize();
        let mut file = fs::OpenOptions::new();
        file.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        let reservation = file.open(journal.join(fingerprint)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                RequesterError::DuplicateAttempt
            } else {
                RequesterError::WriteJournalUnavailable
            }
        })?;
        reservation
            .sync_all()
            .map_err(|_| RequesterError::WriteJournalUnavailable)?;
        #[cfg(unix)]
        fs::File::open(journal)
            .and_then(|directory| directory.sync_all())
            .map_err(|_| RequesterError::WriteJournalUnavailable)?;
        Ok(())
    }

    async fn exchange(
        &self,
        method: reqwest::Method,
        target: &str,
        fields: &[(&str, &str)],
        limit: u64,
    ) -> R<Page> {
        let url = local_url(&self.source.base_url, target)?;
        let mut request: RequestBuilder = self
            .source
            .http
            .request(method.clone(), url.clone())
            .header(header::ACCEPT_ENCODING, "identity");
        if let Some(cookie) = self.cookies.cookies(&url) {
            request = request.header(header::COOKIE, cookie);
        }
        if method == reqwest::Method::POST {
            let mut encoded = url.clone();
            encoded.set_query(None);
            {
                let mut pairs = encoded.query_pairs_mut();
                for (name, value) in fields {
                    pairs.append_pair(name, value);
                }
            }
            let body = encoded.query().unwrap_or_default().to_owned();
            request = request
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(
                    header::ORIGIN,
                    self.source.base_url.origin().ascii_serialization(),
                )
                .body(body);
        }
        let response = self
            .source
            .send_guarded_with_limits_using(
                request,
                Some(limit),
                false,
                "alaveteli_requester",
                |request| self.source.execute_guarded_request(request),
            )
            .await
            .map_err(|_| RequesterError::Transport)?;
        if response.final_url != url {
            return Err(RequesterError::InvalidResponse);
        }
        let mut set_cookies = response.headers.get_all(header::SET_COOKIE).iter();
        self.cookies.set_cookies(&mut set_cookies, &url);
        Ok(Page {
            status: response.status,
            headers: response.headers.clone(),
            body: response.body.clone(),
        })
    }

    async fn get(&self, target: &str) -> R<Page> {
        self.exchange(reqwest::Method::GET, target, &[], HTML_LIMIT)
            .await
    }

    async fn post(&self, target: &str, fields: &[(&str, &str)]) -> R<Page> {
        self.exchange(reqwest::Method::POST, target, fields, HTML_LIMIT)
            .await
    }

    async fn delivery_notice(&self, target: &str, followup: bool) -> RequesterDelivery {
        let Ok(page) = self.get(target).await else {
            return RequesterDelivery::Unconfirmed;
        };
        let Ok(html) = page.html() else {
            return RequesterDelivery::Unconfirmed;
        };
        let notice = if followup {
            has_text(
                html,
                "#notice",
                "Your follow up message has been sent on its way.",
            )
        } else {
            has_element(html, ".request-sent-message")
        };
        if page.status == StatusCode::OK && notice && !has_element(html, "#error") {
            RequesterDelivery::SourceReportedSent
        } else {
            RequesterDelivery::Unconfirmed
        }
    }

    async fn session_is_authenticated(&self) -> R<bool> {
        let page = self.get("/profile/sign_in").await?;
        match page.status {
            StatusCode::FOUND | StatusCode::SEE_OTHER => {
                let location = page
                    .headers
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(RequesterError::InvalidResponse)?;
                let url = local_url(&self.source.base_url, location)?;
                Ok(url.path() == "/")
            }
            StatusCode::OK => {
                parse_form(page.html()?, "signin_form")?;
                Ok(false)
            }
            _ => Err(RequesterError::Rejected),
        }
    }

    fn clear_session(&mut self) {
        self.state = SessionState::SignedOut;
        self.cookies = Arc::new(Jar::default());
    }

    /// Request a confirmation email for a fictional or explicitly authorized account.
    /// Upstream intentionally returns the same response for existing accounts.
    pub async fn register(
        &mut self,
        name: &str,
        email: &str,
        password: &str,
        approved: bool,
    ) -> R<()> {
        self.authorize(approved)?;
        if self.state != SessionState::SignedOut
            || name.trim().is_empty()
            || email.trim().is_empty()
            || password.is_empty()
            || name.len() > 256
            || email.len() > 320
            || password.len() > 1024
        {
            return Err(RequesterError::Rejected);
        }
        let page = self.get("/profile/sign_in").await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let form = parse_form(page.html()?, "signup_form")?;
        let action = local_url(&self.source.base_url, &form.action)?;
        if action.path() != "/profile/sign_up" || action.query().is_some() {
            return Err(RequesterError::InvalidResponse);
        }
        let token = hidden(&form, "token")?;
        self.reserve("registration", &[email])?;
        let response = self
            .post(
                action.as_str(),
                &[
                    ("token", token),
                    ("user_signup[name]", name),
                    ("user_signup[email]", email),
                    ("user_signup[password]", password),
                    ("user_signup[password_confirmation]", password),
                ],
            )
            .await?;
        if response.status == StatusCode::OK
            && has_element(response.html()?, ".confirmation_heading")
        {
            Ok(())
        } else {
            Err(RequesterError::Rejected)
        }
    }

    /// Consume one same-origin confirmation link after explicit authorization.
    /// The local write journal records the attempt. Treat the link as a secret
    /// because the upstream may still accept it outside this journal.
    pub async fn confirm(&mut self, confirmation_url: &str, approved: bool) -> R<()> {
        self.authorize(approved)?;
        // A pre-existing session must not make an invalid link look successful.
        self.clear_session();
        let url = local_url(&self.source.base_url, confirmation_url)?;
        let token = url
            .path()
            .strip_prefix("/c/")
            .filter(|v| !v.is_empty() && !v.contains('/'))
            .ok_or(RequesterError::InvalidResponse)?;
        if url.query().is_some() {
            return Err(RequesterError::InvalidResponse);
        }
        self.reserve("confirmation", &[token])?;
        let page = self.get(url.as_str()).await?;
        if !page.status.is_redirection() || !self.session_is_authenticated().await? {
            return Err(RequesterError::Rejected);
        }
        self.state = SessionState::Authenticated;
        Ok(())
    }

    /// Authenticate without persisting passwords or cookies to disk.
    /// An authenticator challenge waits for one operator-supplied code in this session.
    pub async fn login(&mut self, email: &str, password: &str) -> R<()> {
        self.clear_session();
        if email.is_empty() || email.len() > 320 || password.is_empty() || password.len() > 1024 {
            return Err(RequesterError::Rejected);
        }
        let page = self.get("/profile/sign_in").await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let form = parse_form(page.html()?, "signin_form")?;
        let action = local_url(&self.source.base_url, &form.action)?;
        if action.path() != "/profile/sign_in" || action.query().is_some() {
            return Err(RequesterError::InvalidResponse);
        }
        let token = hidden(&form, "token")?;
        let response = self
            .post(
                action.as_str(),
                &[
                    ("token", token),
                    ("user_signin[email]", email),
                    ("user_signin[password]", password),
                ],
            )
            .await?;
        if response.status == StatusCode::OK {
            if has_element(response.html()?, ".confirmation_heading") {
                return Err(RequesterError::Rejected);
            }
            parse_form(response.html()?, "signin_form")?;
            return Err(RequesterError::Rejected);
        }
        if !response.status.is_redirection() {
            return Err(RequesterError::Rejected);
        }
        if let Some(location) = response.headers.get(header::LOCATION) {
            let location = location
                .to_str()
                .map_err(|_| RequesterError::InvalidResponse)?;
            let target = local_url(&self.source.base_url, location)?;
            if target.path() == AUTHENTICATOR_PATH {
                if target.query().is_some()
                    || !matches!(response.status, StatusCode::FOUND | StatusCode::SEE_OTHER)
                {
                    return Err(RequesterError::InvalidResponse);
                }
                self.state = SessionState::AuthenticatorPending;
                return Err(RequesterError::AuthenticatorRequired);
            }
        }
        if !self.session_is_authenticated().await? {
            return Err(RequesterError::Rejected);
        }
        self.state = SessionState::Authenticated;
        Ok(())
    }

    /// Complete the pending sign-in with one manually supplied authenticator code.
    /// The code is sent once and an incomplete exchange clears the local session.
    pub async fn finish_login(&mut self, code: &str) -> R<()> {
        if self.state != SessionState::AuthenticatorPending {
            return Err(RequesterError::SessionRequired);
        }
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(RequesterError::Rejected);
        }
        self.state = SessionState::SignedOut;
        let result = self.submit_authenticator_code(code).await;
        if result.is_ok() {
            self.state = SessionState::Authenticated;
        } else {
            self.clear_session();
        }
        result
    }

    async fn submit_authenticator_code(&self, code: &str) -> R<()> {
        let page = self.get(AUTHENTICATOR_PATH).await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let form = parse_selected_form(
            page.html()?,
            "form[method=post]:has(input[name=otp_code][autocomplete=one-time-code])",
            "input[name*=otp]:not([name=otp_code])",
        )?;
        let action = local_url(&self.source.base_url, &form.action)?;
        if action.path() != AUTHENTICATOR_PATH || action.query().is_some() {
            return Err(RequesterError::InvalidResponse);
        }
        // The stock pending sign-in form can render this field empty.
        let csrf = form
            .hidden
            .get("authenticity_token")
            .ok_or(RequesterError::InvalidResponse)?;
        let response = self
            .post(
                action.as_str(),
                &[("authenticity_token", csrf), ("otp_code", code)],
            )
            .await?;
        if !response.status.is_redirection() || !self.session_is_authenticated().await? {
            return Err(RequesterError::Rejected);
        }
        Ok(())
    }

    /// End an authenticated session or cancel a pending sign-in.
    pub async fn logout(&mut self) -> R<()> {
        if self.state == SessionState::AuthenticatorPending {
            self.clear_session();
            return Ok(());
        }
        if self.state != SessionState::Authenticated {
            return Err(RequesterError::SessionRequired);
        }
        let response = self.get("/profile/sign_out").await;
        self.clear_session();
        let response = response?;
        if !response.status.is_redirection() {
            return Err(RequesterError::Rejected);
        }
        Ok(())
    }

    async fn require_session(&mut self) -> R<()> {
        if self.state != SessionState::Authenticated {
            return Err(RequesterError::SessionRequired);
        }
        if !self.session_is_authenticated().await? {
            self.clear_session();
            return Err(RequesterError::SessionRequired);
        }
        Ok(())
    }

    /// Preview a request without sending it to an authority.
    pub async fn preview_request(
        &mut self,
        authority_slug: &str,
        title: &str,
        body: &str,
    ) -> R<PreparedRequesterRequest> {
        self.authorize(true)?;
        self.require_session().await?;
        if !valid_slug(authority_slug)
            || title.trim().is_empty()
            || title.len() > 512
            || body.trim().is_empty()
            || body.len() > 1024 * 1024
        {
            return Err(RequesterError::Rejected);
        }
        let page = self.get(&format!("/new/{authority_slug}")).await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let form = parse_form(page.html()?, "write_form")?;
        let action = local_url(&self.source.base_url, &form.action)?;
        if action.path() != "/new" || action.query().is_some() {
            return Err(RequesterError::InvalidResponse);
        }
        let csrf = hidden(&form, "authenticity_token")?;
        let body_id = hidden(&form, "info_request[public_body_id]")?;
        if !body_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(RequesterError::InvalidResponse);
        }
        let page = self
            .post(
                action.as_str(),
                &[
                    ("authenticity_token", csrf),
                    ("info_request[public_body_id]", body_id),
                    ("info_request[title]", title),
                    ("outgoing_message[body]", body),
                    ("submitted_new_request", "1"),
                    ("preview", "1"),
                ],
            )
            .await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let preview = parse_form(page.html()?, "preview_form").map_err(|error| match error {
            RequesterError::ChallengeRequired => error,
            _ => RequesterError::Rejected,
        })?;
        let action = local_url(&self.source.base_url, &preview.action)?;
        if action.path() != "/new"
            || action.query().is_some()
            || hidden(&preview, "info_request[public_body_id]")? != body_id
            || hidden(&preview, "info_request[title]")? != title
            || hidden(&preview, "outgoing_message[body]")? != body
            || hidden(&preview, "preview")? != "0"
        {
            return Err(RequesterError::InvalidResponse);
        }
        Ok(PreparedRequesterRequest {
            action: action.to_string(),
            csrf: hidden(&preview, "authenticity_token")?.to_owned(),
            body_id: body_id.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
        })
    }

    /// Send the exact reviewed draft only after explicit per-action authorization.
    pub async fn submit_request(
        &mut self,
        prepared: PreparedRequesterRequest,
        approved: bool,
    ) -> R<RequesterRequest> {
        self.authorize(approved)?;
        self.require_session().await?;
        self.reserve(
            "request",
            &[&prepared.body_id, &prepared.title, &prepared.body],
        )?;
        let page = self
            .post(
                &prepared.action,
                &[
                    ("authenticity_token", &prepared.csrf),
                    ("info_request[public_body_id]", &prepared.body_id),
                    ("info_request[title]", &prepared.title),
                    ("outgoing_message[body]", &prepared.body),
                    ("submitted_new_request", "1"),
                    ("preview", "0"),
                    ("submit", "Send and publish request"),
                ],
            )
            .await?;
        if !page.status.is_redirection() {
            return Err(RequesterError::Rejected);
        }
        let location = page
            .headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or(RequesterError::InvalidResponse)?;
        let url = local_url(&self.source.base_url, location)?;
        let slug = url
            .path()
            .strip_prefix("/request/")
            .filter(|slug| valid_slug(slug))
            .ok_or(RequesterError::InvalidResponse)?;
        if url.query().is_some() {
            return Err(RequesterError::InvalidResponse);
        }
        Ok(RequesterRequest {
            slug: slug.to_owned(),
            delivery: self.delivery_notice(url.as_str(), false).await,
        })
    }

    /// Read correspondence and discover same-origin downloadable attachments.
    pub async fn read_thread(&mut self, slug: &str) -> R<RequesterThread> {
        self.require_session().await?;
        if !valid_slug(slug) {
            return Err(RequesterError::Rejected);
        }
        let page = self.get(&format!("/request/{slug}")).await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let document = Html::parse_document(page.html()?);
        let text =
            Selector::parse(".correspondence_text").map_err(|_| RequesterError::InvalidResponse)?;
        let links = Selector::parse(".list-of-attachments li.attachment a[href]")
            .map_err(|_| RequesterError::InvalidResponse)?;
        let correspondence = document
            .select(&text)
            .map(|node| node.text().collect::<Vec<_>>().join(" "))
            .collect();
        let mut seen = HashSet::new();
        let mut attachments = Vec::new();
        let prefix = format!("/request/{slug}/response/");
        for node in document.select(&links) {
            let href = node
                .value()
                .attr("href")
                .ok_or(RequesterError::InvalidResponse)?;
            let url = local_url(&self.source.base_url, href)?;
            let rest = match url.path().strip_prefix(&prefix) {
                Some(rest) => rest,
                None => continue,
            };
            let (id, attachment) = match rest.split_once("/attach/") {
                Some(parts) => parts,
                None => continue,
            };
            if attachment.starts_with("html/")
                || !matches!(url.query(), None | Some("cookie_passthrough=1"))
            {
                continue;
            }
            let incoming_id = match id.parse::<i64>() {
                Ok(id) if id > 0 => id,
                _ => continue,
            };
            if seen.insert(url.to_string()) {
                attachments.push(RequesterAttachment {
                    incoming_id,
                    path: url.to_string(),
                });
            }
        }
        Ok(RequesterThread {
            correspondence,
            attachments,
        })
    }

    /// Download one discovered attachment with bounded bytes and no redirects.
    pub async fn download_attachment(&mut self, attachment: &RequesterAttachment) -> R<Vec<u8>> {
        self.require_session().await?;
        let page = self
            .exchange(
                reqwest::Method::GET,
                &attachment.path,
                &[],
                ATTACHMENT_LIMIT,
            )
            .await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        if page
            .headers
            .get_all(header::CONTENT_ENCODING)
            .iter()
            .any(|value| {
                value
                    .to_str()
                    .map_or(true, |encoding| !encoding.eq_ignore_ascii_case("identity"))
            })
        {
            return Err(RequesterError::InvalidResponse);
        }
        Ok(page.body.clone())
    }

    /// Preview a follow-up to a particular incoming response.
    pub async fn preview_followup(
        &mut self,
        slug: &str,
        incoming_id: i64,
        body: &str,
    ) -> R<PreparedRequesterFollowup> {
        self.authorize(true)?;
        self.require_session().await?;
        if !valid_slug(slug)
            || incoming_id <= 0
            || body.trim().is_empty()
            || body.len() > 1024 * 1024
        {
            return Err(RequesterError::Rejected);
        }
        let page = self
            .get(&format!("/request/{slug}/followups/new/{incoming_id}"))
            .await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let form = parse_form(page.html()?, "followup_form")?;
        let action = local_url(&self.source.base_url, &form.action)?;
        if action.path() != format!("/request/{slug}/followups/preview")
            || !valid_followup_query(&action, incoming_id, false)
        {
            return Err(RequesterError::InvalidResponse);
        }
        let page = self
            .post(
                action.as_str(),
                &[
                    ("authenticity_token", hidden(&form, "authenticity_token")?),
                    ("outgoing_message[body]", body),
                    ("outgoing_message[what_doing]", "normal_sort"),
                    ("submitted_followup", "1"),
                ],
            )
            .await?;
        if page.status != StatusCode::OK {
            return Err(RequesterError::Rejected);
        }
        let preview = parse_form(page.html()?, "preview_form").map_err(|error| match error {
            RequesterError::ChallengeRequired => error,
            _ => RequesterError::Rejected,
        })?;
        let action = local_url(&self.source.base_url, &preview.action)?;
        if action.path() != format!("/request/{slug}/followups")
            || !valid_followup_query(&action, incoming_id, true)
            || hidden(&preview, "outgoing_message[body]")? != body
            || hidden(&preview, "outgoing_message[what_doing]")? != "normal_sort"
        {
            return Err(RequesterError::InvalidResponse);
        }
        Ok(PreparedRequesterFollowup {
            action: action.to_string(),
            csrf: hidden(&preview, "authenticity_token")?.to_owned(),
            slug: slug.to_owned(),
            incoming_id,
            body: body.to_owned(),
        })
    }

    /// Send the exact reviewed follow-up after explicit per-action authorization.
    pub async fn submit_followup(
        &mut self,
        prepared: PreparedRequesterFollowup,
        approved: bool,
    ) -> R<RequesterDelivery> {
        self.authorize(approved)?;
        self.require_session().await?;
        self.reserve(
            "followup",
            &[
                &prepared.slug,
                &prepared.incoming_id.to_string(),
                &prepared.body,
            ],
        )?;
        let page = self
            .post(
                &prepared.action,
                &[
                    ("authenticity_token", &prepared.csrf),
                    ("outgoing_message[body]", &prepared.body),
                    ("outgoing_message[what_doing]", "normal_sort"),
                    ("submitted_followup", "1"),
                    ("submit", "Send and publish message"),
                ],
            )
            .await?;
        if !page.status.is_redirection() {
            return Err(RequesterError::Rejected);
        }
        let location = page
            .headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or(RequesterError::InvalidResponse)?;
        let url = local_url(&self.source.base_url, location)?;
        if url.path() != format!("/request/{}", prepared.slug) || url.query().is_some() {
            return Err(RequesterError::InvalidResponse);
        }
        Ok(self.delivery_notice(url.as_str(), true).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_survives_reopening_and_stays_scoped_to_the_origin() {
        let root = tempfile::tempdir().unwrap();
        let journal = root.path().join("attempts");
        let reserve = |origin: &str| {
            let mut client = RequesterClient::new(origin).unwrap();
            client.enable_writes(&journal).unwrap();
            client.reserve("followup", &["fictional", "7", "Fictional message"])
        };
        assert_eq!(reserve("https://source.invalid"), Ok(()));
        assert_eq!(
            reserve("https://source.invalid"),
            Err(RequesterError::DuplicateAttempt)
        );
        assert_eq!(reserve("https://other.invalid"), Ok(()));
        let reservations: Vec<_> = fs::read_dir(&journal)
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(reservations.len(), 2);
        for reservation in reservations {
            assert_eq!(reservation.file_name().len(), 64);
            assert_eq!(reservation.metadata().unwrap().len(), 0);
        }
    }

    #[test]
    fn extracts_only_a_named_form_and_rejects_challenges() {
        let html = r#"<form id="signup_form" action="/profile/sign_up">
          <input type="hidden" name="token" value="fictional">
          <input name="user_signup[email]"></form>"#;
        let form = parse_form(html, "signup_form").unwrap();
        assert_eq!(form.action, "/profile/sign_up");
        assert_eq!(
            form.hidden.get("token").map(String::as_str),
            Some("fictional")
        );
        assert!(parse_form(
            "<form id='signup_form'><div class='g-recaptcha'></div></form>",
            "signup_form"
        )
        .is_err());
        assert!(parse_form("<form id='wrong'></form>", "signup_form").is_err());
    }

    #[cfg(feature = "sdk-regression-fixture")]
    fn authenticator_fixture(
        challenge_location: &'static str,
        challenge_action: &'static str,
        permits_code: bool,
    ) -> RequesterClient {
        RequesterClient::new("https://source.invalid")
            .unwrap()
            .with_sdk_fixture_transport(move |request| async move {
                let mut reply = http::Response::builder();
                let cookie = request
                    .headers()
                    .get(header::COOKIE)
                    .and_then(|value| value.to_str().ok());
                let body = match (request.method().as_str(), request.url().path()) {
                    ("GET", "/profile/sign_in") if cookie == Some("login=active") => {
                        reply = reply.status(302).header("location", "/");
                        String::new()
                    }
                    ("GET", "/profile/sign_in") => {
                        r#"<form id="signin_form" action="/profile/sign_in">
                            <input type="hidden" name="token" value="fictional">
                           </form>"#
                            .to_owned()
                    }
                    ("POST", "/profile/sign_in") => {
                        assert!(cookie.is_none());
                        reply = reply
                            .status(302)
                            .header("location", challenge_location)
                            .header("set-cookie", "login=pending; Path=/; Secure");
                        String::new()
                    }
                    ("GET", AUTHENTICATOR_PATH) => {
                        assert_eq!(cookie, Some("login=pending"));
                        format!(
                            r#"<form method="post" action="{challenge_action}">
                            <input type="hidden" name="authenticity_token" value="fictional">
                            <input name="otp_code" autocomplete="one-time-code">
                           </form>"#
                        )
                    }
                    ("POST", AUTHENTICATOR_PATH) => {
                        assert_eq!(cookie, Some("login=pending"));
                        assert_eq!(
                            request.body().and_then(reqwest::Body::as_bytes),
                            Some(&b"authenticity_token=fictional&otp_code=042618"[..])
                        );
                        if permits_code {
                            reply = reply
                                .status(302)
                                .header("location", "/")
                                .header("set-cookie", "login=active; Path=/; Secure");
                        }
                        String::new()
                    }
                    ("GET", "/profile/sign_out") => {
                        assert_eq!(cookie, Some("login=active"));
                        reply = reply.status(302).header("location", "/");
                        String::new()
                    }
                    _ => panic!("unexpected requester fixture exchange"),
                };
                Ok((reply.body(body).unwrap().into(), request.url().clone()))
            })
    }

    #[cfg(feature = "sdk-regression-fixture")]
    #[tokio::test]
    async fn requester_sign_in_reports_an_authenticator_challenge() {
        let mut client = authenticator_fixture(AUTHENTICATOR_PATH, AUTHENTICATOR_PATH, true);
        assert_eq!(
            client.finish_login("042618").await,
            Err(RequesterError::SessionRequired)
        );
        assert_eq!(
            client
                .login("requester@example.invalid", "fictional-password")
                .await,
            Err(RequesterError::AuthenticatorRequired)
        );
        assert!(matches!(
            client.read_thread("fictional-request").await,
            Err(RequesterError::SessionRequired)
        ));
        assert_eq!(
            client.finish_login("non-digit").await,
            Err(RequesterError::Rejected)
        );
        assert_eq!(client.finish_login("042618").await, Ok(()));
        assert_eq!(
            client.finish_login("042618").await,
            Err(RequesterError::SessionRequired)
        );
        assert_eq!(client.logout().await, Ok(()));
    }

    #[cfg(feature = "sdk-regression-fixture")]
    #[tokio::test]
    async fn requester_clears_invalid_cancelled_and_rejected_authenticator_attempts() {
        let mut client = authenticator_fixture(
            "https://elsewhere.invalid/profile/sign_in/two_factor",
            AUTHENTICATOR_PATH,
            false,
        );
        assert_eq!(
            client
                .login("requester@example.invalid", "fictional-password")
                .await,
            Err(RequesterError::InvalidResponse)
        );
        assert_eq!(
            client.finish_login("042618").await,
            Err(RequesterError::SessionRequired)
        );

        for (action, error) in [
            ("/profile/sign_in", RequesterError::InvalidResponse),
            (AUTHENTICATOR_PATH, RequesterError::Rejected),
        ] {
            let mut client = authenticator_fixture(AUTHENTICATOR_PATH, action, false);
            assert_eq!(
                client
                    .login("requester@example.invalid", "fictional-password")
                    .await,
                Err(RequesterError::AuthenticatorRequired)
            );
            assert_eq!(client.finish_login("042618").await, Err(error));
            assert_eq!(
                client.finish_login("042618").await,
                Err(RequesterError::SessionRequired)
            );
        }

        let mut client = authenticator_fixture(AUTHENTICATOR_PATH, AUTHENTICATOR_PATH, false);
        assert_eq!(
            client
                .login("requester@example.invalid", "fictional-password")
                .await,
            Err(RequesterError::AuthenticatorRequired)
        );
        assert_eq!(client.logout().await, Ok(()));
        assert_eq!(
            client.finish_login("042618").await,
            Err(RequesterError::SessionRequired)
        );
    }

    #[test]
    fn same_origin_routes_reject_redirects_and_encoded_traversal() {
        let base = reqwest::Url::parse("https://source.invalid/").unwrap();
        assert!(local_url(&base, "/profile/sign_in").is_ok());
        for unsafe_url in [
            "//elsewhere.invalid/profile/sign_in",
            "http://source.invalid/profile/sign_in",
            "https://name:pass@source.invalid/profile/sign_in",
            "/new/%2e%2e/profile/sign_in",
            "/new/../profile/sign_in",
        ] {
            assert!(local_url(&base, unsafe_url).is_err());
        }
    }

    #[test]
    fn followup_query_allows_only_the_pinned_route_parameters() {
        let valid = Url::parse(
            "https://source.invalid/request/example/followups?incoming_message_id=7&request_id=42",
        )
        .unwrap();
        assert!(valid_followup_query(&valid, 7, true));
        let unexpected = Url::parse("https://source.invalid/request/example/followups?incoming_message_id=7&request_id=42&other=1").unwrap();
        assert!(!valid_followup_query(&unexpected, 7, true));
        let duplicate = Url::parse("https://source.invalid/request/example/followups?incoming_message_id=7&incoming_message_id=7&request_id=42").unwrap();
        assert!(!valid_followup_query(&duplicate, 7, true));
    }
}
