use clap::{Parser, Subcommand, ValueEnum};
use fyi_core::db::{DbPool, GlobalSyncStatus};
use fyi_core::deadlines::{
    calculate_deadline, evaluate_overdue, DeadlineInput, StatutoryDeadline, WorkingDayRule,
};
use fyi_core::federation::list_federated_summaries;
use fyi_core::jurisdiction::InstanceRegistry;
use fyi_core::process_events::{export_process_events, migrate_legacy_process_checkpoint};
use fyi_core::provenance::{append_record, verify_chain, verify_chain_with_payloads};
use fyi_core::search::{InMemorySearchIndex, SearchDocument, SearchIndex};
use fyi_core::security::{
    build_provisioning_uri, generate_totp_secret, render_provisioning_qr_ascii, KeyringStore,
};
use fyi_core::sync::{PullReport, PushReport, SyncClient, SyncConfig};
use std::fs::OpenOptions;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use time::{macros::format_description, Date};
use tokio::runtime::Runtime;

mod local;
mod requester;

#[allow(dead_code)]
mod tui;

#[cfg(feature = "dhat-on")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

#[derive(Parser, Debug, Clone)]
#[command(name = "fyi-cli", version, about = "FYI Request System CLI (Rust rewriting)", long_about = None)]
pub struct Cli {
    #[arg(
        long,
        short,
        global = true,
        help = "Path to the configuration settings file"
    )]
    pub config: Option<String>,

    #[arg(
        long,
        short,
        global = true,
        default_value = "fyi_system.db",
        help = "Path to the SQLite database"
    )]
    pub db: String,

    #[arg(long, short, global = true, value_enum, default_value_t = OutputFormat::Text, help = "Output format")]
    pub output_format: OutputFormat,

    #[arg(
        long,
        short = 'v',
        global = true,
        action = clap::ArgAction::Count,
        help = "Increase logging verbosity (-v for debug, -vv for trace)"
    )]
    pub verbose: u8,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum CorrespondenceFormat {
    Json,
    Markdown,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportProfile {
    Standard,
    Strict,
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum Commands {
    #[command(about = "Initialize the SQLite database")]
    InitDb {
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
        #[arg(long, help = "Explicitly adopt a supported existing Python database")]
        migrate_legacy: bool,
    },
    #[command(about = "Import authorities from a CSV file")]
    ImportAuthorities {
        csv_path: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "List all authorities")]
    ListAuthorities {
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Register a local tracked request without submitting it remotely")]
    RegisterRequest {
        authority_slug: String,
        title: String,
        body: String,
        #[arg(long)]
        tags: Option<String>,
        #[arg(long, default_value = "draft")]
        status: String,
        #[arg(long)]
        fyi_request_id: Option<i64>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "List all tracked requests")]
    ListRequests {
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Set status of a tracked request")]
    SetStatus {
        request_id: i64,
        status: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Get request timeline")]
    RequestTimeline {
        request_id: i64,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Export requests to JSON")]
    ExportRequests {
        #[arg(long, default_value = "outputs/requests.json")]
        output: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Import requests from JSON")]
    ImportRequests {
        input: String,
        #[arg(long)]
        replace: bool,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Build prefilled new request URL")]
    BuildPrefilledUrl {
        authority_slug: String,
        title: String,
        body: String,
        #[arg(long)]
        tags: Option<String>,
        #[arg(long)]
        instance: Option<String>,
        #[arg(long, default_value = "https://fyi.org.nz")]
        base_url: String,
    },
    #[command(about = "List built-in jurisdictions and instances")]
    Instances,
    #[command(about = "Ingest RSS or JSON feed")]
    IngestFeed {
        feed_url: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Reconcile local database with incoming feed events")]
    ReconcileEvents {
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Replay explicitly approved Wayback rows with bounded evidence")]
    InternetArchiveReplay {
        #[arg(long)]
        selection: String,
        #[arg(long)]
        allowed_target_host: String,
        #[arg(long)]
        output_dir: String,
        /// Directory for the original entity bytes of each response hop.
        #[arg(long)]
        responses_dir: String,
        #[arg(long)]
        result: String,
        #[arg(long)]
        checkpoint: String,
        #[arg(long)]
        receipt: String,
        /// Fresh WACZ containing each observed encoded response.
        #[arg(long, requires = "archive_link")]
        wacz: Option<String>,
        /// Fresh linkage between the receipt and WACZ records.
        #[arg(long, requires = "wacz")]
        archive_link: Option<String>,
        #[arg(long, default_value_t = 100)]
        max_rows: usize,
        #[arg(long, default_value_t = 16 * 1024 * 1024)]
        max_payload_bytes: usize,
        #[arg(long, default_value_t = 3)]
        max_redirects: usize,
        #[arg(long, default_value = "180.0")]
        max_runtime_seconds: String,
        #[arg(long, default_value = "30.0")]
        request_timeout_seconds: String,
    },
    #[command(about = "Run a private, in-memory requester session over JSON lines")]
    RequesterSession {
        #[arg(long)]
        base_url: String,
        #[arg(
            long,
            requires = "write_journal",
            help = "Allow individually authorized requester writes"
        )]
        enable_writes: bool,
        #[arg(
            long,
            requires = "enable_writes",
            help = "Private directory shared by this operator's requester sessions"
        )]
        write_journal: Option<String>,
    },
    #[command(about = "Acquire request JSON, with optional pinned authority profile")]
    FetchRequestPage {
        request_id: i32,
        #[arg(long, default_value = "https://fyi.org.nz")]
        base_url: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
        /// Use the pinned upstream authority API with FYI_ALAVETELI_AUTHORITY_KEY.
        #[arg(long)]
        authority_api: bool,
        /// Optional path for a v1 acquisition receipt.
        #[arg(long)]
        receipt: Option<String>,
        /// Optional canonical parsed JSON output; requires receipt and raw-file.
        #[arg(long)]
        result_file: Option<String>,
        /// Optional original HTTP response bytes; requires receipt and result-file.
        #[arg(long)]
        raw_file: Option<String>,
        /// Fresh WACZ containing the observed response (which may be private).
        #[arg(long, requires_all = ["archive_link", "receipt"])]
        wacz: Option<String>,
        /// Fresh receipt-to-WACZ linkage file.
        #[arg(long, requires = "wacz")]
        archive_link: Option<String>,
        /// Coordinate with other clients using this shared SQLite pacing database.
        #[arg(long)]
        shared_rate_limit_db: Option<String>,
        /// Shared limiter name (defaults to archive-discovery).
        #[arg(long, requires = "shared_rate_limit_db")]
        rate_limit_name: Option<String>,
        /// Shared minimum request interval in seconds (defaults to 2).
        #[arg(long, requires = "shared_rate_limit_db", value_parser = parse_interval)]
        minimum_interval_seconds: Option<std::time::Duration>,
    },
    #[command(about = "Acquire one public source resource with receipt-linked WACZ")]
    FetchSourceResource {
        /// Root-relative source path, constrained by the selected kind.
        path: String,
        #[arg(long, value_parser = ["request-json", "request-page", "attachment", "authority-feed"])]
        kind: String,
        #[arg(long, default_value = "https://fyi.org.nz")]
        base_url: String,
        #[arg(long)]
        raw_file: String,
        #[arg(long)]
        result_file: String,
        #[arg(long)]
        receipt: String,
        #[arg(long)]
        wacz: String,
        #[arg(long)]
        archive_link: String,
        /// Tighten the byte limit for this response.
        #[arg(long)]
        max_response_bytes: Option<std::num::NonZeroU64>,
        #[arg(long)]
        shared_rate_limit_db: Option<String>,
        #[arg(long, requires = "shared_rate_limit_db")]
        rate_limit_name: Option<String>,
        #[arg(long, requires = "shared_rate_limit_db", value_parser = parse_interval)]
        minimum_interval_seconds: Option<std::time::Duration>,
    },
    #[command(about = "Read existing shared source-pacing state")]
    RateLimitStatus {
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
        #[arg(long, default_value = "archive-discovery")]
        name: String,
        #[arg(long)]
        output: Option<String>,
    },
    #[command(about = "Generate attention report")]
    AttentionReport {
        #[arg(long, default_value = "outputs/attention-report.json")]
        output: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Generate handover document")]
    Handover {
        #[arg(long, default_value = "outputs/handover.md")]
        output: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Write dashboard HTML or JSON")]
    Dashboard {
        #[arg(long, default_value = "outputs/dashboard.html")]
        output: String,
        #[arg(long)]
        json_output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Run single cycle monitor")]
    RunCycle {
        feed_url: String,
        #[arg(long, default_value = "outputs")]
        outputs_dir: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Run continuous monitoring scheduler")]
    Scheduler {
        feed_url: String,
        #[arg(long, default_value_t = 3600)]
        interval_seconds: u64,
        #[arg(long, default_value = "outputs")]
        outputs_dir: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
        #[arg(long)]
        once: bool,
    },
    #[command(about = "Start web dashboard and API server")]
    Serve {
        #[arg(long)]
        host: Option<String>,
        #[arg(long, default_value_t = 8000)]
        port: u16,
        #[arg(long)]
        settings: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Get stored local request fields and history")]
    RequestDetail {
        request_id: i64,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Export single request detail")]
    ExportRequest {
        request_id: i32,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Draft a follow-up letter")]
    FollowUpDraft {
        request_id: i32,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Generate attachment manifest JSON")]
    AttachmentManifest {
        request_id: i32,
        #[arg(long, default_value = "outputs/attachment-manifest.json")]
        output: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Generate attachment manifest CSV")]
    AttachmentManifestCsv {
        request_id: i32,
        #[arg(long, default_value = "outputs/attachment-manifest.csv")]
        output: String,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Generate follow-up variants")]
    FollowUpVariants {
        request_id: i32,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Generate full follow-up pack")]
    FollowUpPack {
        request_id: i32,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Generate response triage report")]
    TriageReport {
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Analyze response content")]
    ResponseAnalysis {
        request_id: i32,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Determine next best action for request")]
    NextBestAction {
        request_id: i32,
        #[arg(long, default_value = "neutral")]
        tone: String,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Get full correspondence pack")]
    CorrespondencePack {
        request_id: i32,
        #[arg(long, value_enum, default_value_t = CorrespondenceFormat::Json)]
        format: CorrespondenceFormat,
        #[arg(long)]
        output: Option<String>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Export complete bundle for a request")]
    ExportBundle {
        request_id: i32,
        #[arg(long)]
        output_dir: Option<String>,
        #[arg(long, value_enum, default_value_t = ExportProfile::Strict)]
        profile: ExportProfile,
        #[arg(long)]
        no_sanitize: bool,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Export public-safe process events for archive consumers")]
    ExportProcessEvents {
        #[arg(long, default_value = "data/raw/requests")]
        derived_dir: String,
        #[arg(long)]
        output: String,
        #[arg(long)]
        captured_at: String,
        #[arg(long)]
        checkpoint: Option<String>,
        #[arg(long)]
        attachments_output: Option<String>,
        /// Read a legacy Python checkpoint and verify it against saved events.
        #[arg(long, requires_all = ["legacy_events", "checkpoint"])]
        legacy_checkpoint: Option<String>,
        /// Saved NDJSON event rows for the legacy checkpoint's active events.
        #[arg(long, requires = "legacy_checkpoint")]
        legacy_events: Option<String>,
    },
    #[command(about = "Show current loaded settings")]
    ShowSettings {
        #[arg(long)]
        settings: Option<String>,
        #[arg(long)]
        output: Option<String>,
    },
    #[command(about = "Run privacy audit on system databases and files")]
    PrivacyAudit {
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
        #[arg(long)]
        host: Option<String>,
        #[arg(long, default_value = "outputs")]
        outputs_dir: String,
        #[arg(long, value_enum)]
        profile: Option<ExportProfile>,
        #[arg(long)]
        settings: Option<String>,
        #[arg(long)]
        output: Option<String>,
    },
    #[command(about = "Manage MFA for stored credentials")]
    Mfa {
        #[command(subcommand)]
        command: MfaCommand,
    },
    #[command(about = "Inspect and manage offline synchronization")]
    Sync {
        #[command(subcommand)]
        command: SyncCommand,
    },
    #[command(
        about = "Experimental: compute and evaluate statutory FOI/OIA deadlines (bleeding-edge)"
    )]
    Deadline {
        #[command(subcommand)]
        command: DeadlineCommand,
    },
    #[command(about = "Experimental: full-text search demos (bleeding-edge)")]
    Search {
        #[command(subcommand)]
        command: SearchCommand,
    },
    #[command(about = "Experimental: multi-jurisdiction federation catalog (bleeding-edge)")]
    Federation {
        #[command(subcommand)]
        command: FederationCommand,
    },
    #[command(about = "Experimental: archive provenance hash-chain demos (bleeding-edge)")]
    Provenance {
        #[command(subcommand)]
        command: ProvenanceCommand,
    },
    #[command(about = "Offline verification of a versioned acquisition receipt")]
    VerifyAcquisitionReceipt {
        #[arg(help = "Path to an acquisition-receipt-v1 JSON file")]
        path: String,
        #[arg(
            long,
            help = "Saved canonical result projection to verify by size and SHA-256"
        )]
        result_file: Option<String>,
        #[arg(
            long,
            help = "Original HTTP response bytes to verify against the receipt"
        )]
        raw_file: Option<String>,
        #[arg(
            long,
            conflicts_with = "raw_file",
            help = "Directory of ordered Wayback response bodies to verify"
        )]
        responses_dir: Option<String>,
        #[arg(
            long,
            requires = "archive_link",
            help = "WACZ to verify against the source or replay receipt"
        )]
        wacz: Option<String>,
        #[arg(long, requires = "wacz", help = "Receipt-to-WACZ linkage file")]
        archive_link: Option<String>,
    },
    #[command(about = "Run Model Context Protocol (MCP) server")]
    McpServer,
    #[command(about = "Browse a read-only local request snapshot (redacted by default)")]
    Tui,
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum DeadlineCommand {
    #[command(about = "Compute a statutory deadline (JSON StatutoryDeadline)")]
    Compute {
        #[arg(long, help = "Start date YYYY-MM-DD")]
        start: String,
        #[arg(long, help = "Number of statutory days")]
        days: u32,
        #[arg(
            long,
            help = "Count calendar days instead of weekdays-only working days"
        )]
        calendar: bool,
    },
    #[command(about = "Evaluate overdue status for a due date (JSON OverdueStatus)")]
    Evaluate {
        #[arg(long, help = "Due date YYYY-MM-DD")]
        due: String,
        #[arg(long, help = "As-of date YYYY-MM-DD")]
        as_of: String,
    },
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum SearchCommand {
    #[command(about = "Query built-in sample FOI documents via InMemorySearchIndex")]
    Query {
        #[arg(help = "Free-text search query")]
        query: String,
        #[arg(long, default_value_t = 10, help = "Maximum hits to return")]
        limit: usize,
    },
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum FederationCommand {
    #[command(about = "List FederatedInstanceSummary rows from the default embedded catalog")]
    List,
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum ProvenanceCommand {
    #[command(about = "Verify a demo hash chain built from sample payloads (JSON result)")]
    Verify,
    #[command(about = "Append demo provenance records and print the chain + verify result")]
    AppendDemo,
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum SyncCommand {
    #[command(about = "Show offline sync status")]
    Status {
        #[arg(long)]
        request_id: Option<i64>,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Pull remote FYI updates into the local database")]
    Pull {
        #[arg(long, default_value = "https://fyi.org.nz")]
        base_url: String,
        #[arg(long)]
        feed_url: Option<String>,
        #[arg(long, default_value_t = 300)]
        interval_seconds: u64,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
        /// Receipt for a single incremental API pull; requires raw and result files.
        #[arg(long)]
        receipt: Option<String>,
        #[arg(long)]
        raw_file: Option<String>,
        #[arg(long)]
        result_file: Option<String>,
        /// Fresh WACZ containing the observed API response.
        #[arg(long, requires_all = ["archive_link", "receipt"])]
        wacz: Option<String>,
        #[arg(long, requires = "wacz")]
        archive_link: Option<String>,
    },
    #[command(about = "Push dirty local requests to FYI")]
    Push {
        #[arg(long, default_value = "https://fyi.org.nz")]
        base_url: String,
        #[arg(long, default_value_t = 3)]
        max_retries: u32,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
        /// Receipt output is unavailable until sync transport evidence is supported.
        #[arg(long)]
        receipt: Option<String>,
    },
    #[command(about = "List local sync conflicts")]
    Conflicts {
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
    #[command(about = "Resolve a local sync conflict")]
    ResolveConflict {
        request_id: i64,
        #[arg(long)]
        mark_clean: bool,
        #[arg(long, default_value = "fyi_system.db")]
        db: String,
    },
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum MfaCommand {
    #[command(about = "Generate and store a TOTP secret for an account")]
    Setup {
        account: String,
        #[arg(long, default_value = "FYI CLI")]
        issuer: String,
        #[arg(long, default_value = "fyi-cli")]
        service: String,
    },
    #[command(about = "Verify a TOTP code for an account")]
    Verify {
        account: String,
        code: String,
        #[arg(long)]
        timestamp: Option<u64>,
        #[arg(long, default_value = "fyi-cli")]
        service: String,
    },
    #[command(about = "List accounts with MFA configured")]
    Status {
        #[arg(long, default_value = "fyi-cli")]
        service: String,
    },
    #[command(about = "Remove MFA for an account")]
    Remove {
        account: String,
        #[arg(long, default_value = "fyi-cli")]
        service: String,
    },
}

fn main() {
    run_cli(|client| client, |client| client, |client| client);
}

#[cfg(feature = "sdk-regression-fixture")]
#[allow(dead_code)] // Called only by the separate stock CLI test example.
pub(crate) fn run_stock_fixture(
    configure: fn(fyi_core::sync::RequestEvidenceClient) -> fyi_core::sync::RequestEvidenceClient,
) {
    run_cli(configure, |client| client, |client| client);
}

#[cfg(feature = "sdk-regression-fixture")]
#[allow(dead_code)] // Called only by the separate requester CLI test example.
pub(crate) fn run_requester_fixture(
    configure: fn(fyi_core::sync::RequesterClient) -> fyi_core::sync::RequesterClient,
) {
    run_cli(|client| client, configure, |client| client);
}

#[cfg(feature = "sdk-regression-fixture")]
#[allow(dead_code)] // Called only by the separate resource CLI test example.
pub(crate) fn run_resource_fixture(
    configure: fn(
        fyi_core::sync::SourceResourceEvidenceClient,
    ) -> fyi_core::sync::SourceResourceEvidenceClient,
) {
    run_cli(|client| client, |client| client, configure);
}

fn run_cli(
    configure: fn(fyi_core::sync::RequestEvidenceClient) -> fyi_core::sync::RequestEvidenceClient,
    configure_requester: fn(fyi_core::sync::RequesterClient) -> fyi_core::sync::RequesterClient,
    configure_resource: fn(
        fyi_core::sync::SourceResourceEvidenceClient,
    ) -> fyi_core::sync::SourceResourceEvidenceClient,
) {
    let args = Cli::parse();
    // TUI diagnostics and profiling must never emit captured view contents/files.
    if matches!(args.command, Commands::Tui) {
        tui::runtime::run(Path::new(&args.db), args.output_format);
        return;
    }
    #[cfg(feature = "dhat-on")]
    let _profiler = dhat::Profiler::new_heap();

    // Logging: RUST_LOG env var takes precedence; otherwise -v/-vv raises the
    // default level above the CLI's baseline "warn". User-facing CLI output
    // (println!) is unaffected -- this only governs diagnostic tracing spans.
    let default_level = match args.verbose {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    };
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default_level)),
        )
        .init();

    match &args.command {
        Commands::InitDb { .. }
        | Commands::ImportAuthorities { .. }
        | Commands::ListAuthorities { .. }
        | Commands::RegisterRequest { .. }
        | Commands::ListRequests { .. }
        | Commands::SetStatus { .. }
        | Commands::RequestTimeline { .. }
        | Commands::RequestDetail { .. }
        | Commands::ExportRequests { .. }
        | Commands::ImportRequests { .. } => {
            local::run(&args.command, args.output_format);
        }
        Commands::BuildPrefilledUrl {
            authority_slug,
            title,
            body,
            tags,
            instance,
            base_url,
        } => {
            let registry = InstanceRegistry::embedded().unwrap_or_default();
            let resolved_base_url = instance
                .as_deref()
                .and_then(|instance_id| {
                    registry
                        .get(instance_id)
                        .map(|instance| instance.base_url.clone())
                })
                .unwrap_or_else(|| base_url.clone());

            let runtime = Runtime::new().unwrap_or_else(|error| {
                eprintln!("Failed to create async runtime: {error}");
                std::process::exit(1);
            });

            match runtime.block_on(async {
                let client = SyncClient::new(&resolved_base_url)?;
                client
                    .build_prefilled_url(authority_slug, title, body, tags.as_deref())
                    .await
            }) {
                Ok(url) => println!("Prefilled URL: {url}"),
                Err(error) => {
                    eprintln!("Failed to build prefilled URL: {error}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Instances => {
            let registry = InstanceRegistry::embedded().unwrap_or_default();
            for instance in registry.list() {
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    instance.id,
                    instance.country,
                    instance.locale,
                    instance.base_url,
                    instance.foi_law.law_name,
                    format!("{:?}", instance.status).to_ascii_lowercase()
                );
            }
        }
        Commands::IngestFeed { .. } => unsupported_command("ingest-feed"),
        Commands::ReconcileEvents { .. } => unsupported_command("reconcile-events"),
        Commands::InternetArchiveReplay {
            selection,
            allowed_target_host,
            output_dir,
            responses_dir,
            result,
            checkpoint,
            receipt,
            wacz,
            archive_link,
            max_rows,
            max_payload_bytes,
            max_redirects,
            max_runtime_seconds,
            request_timeout_seconds,
        } => {
            use fyi_core::internet_archive_replay::{
                replay_archive_with_archive, replay_archive_with_evidence, ReplayArchivePaths,
                ReplayConfig, ReplayEvidencePaths,
            };
            let operation = || -> Result<(), Box<dyn std::error::Error>> {
                let config = ReplayConfig {
                    allowed_target_host: allowed_target_host.clone(),
                    max_rows: *max_rows,
                    max_payload_bytes: *max_payload_bytes,
                    max_redirects: *max_redirects,
                    max_runtime_seconds: max_runtime_seconds.parse()?,
                    request_timeout_seconds: request_timeout_seconds.parse()?,
                };
                let paths = ReplayEvidencePaths {
                    selection: Path::new(selection),
                    output_dir: Path::new(output_dir),
                    responses_dir: Path::new(responses_dir),
                    checkpoint: Path::new(checkpoint),
                    result: Path::new(result),
                    receipt: Path::new(receipt),
                };
                let runtime = Runtime::new()?;
                match (wacz, archive_link) {
                    (Some(wacz), Some(link)) => {
                        let archive = ReplayArchivePaths {
                            wacz: Path::new(wacz),
                            link: Path::new(link),
                        };
                        runtime.block_on(replay_archive_with_archive(&paths, &config, &archive))?;
                    }
                    (None, None) => {
                        runtime.block_on(replay_archive_with_evidence(&paths, &config))?;
                    }
                    _ => return Err("WACZ and archive link must be supplied together".into()),
                }
                println!("{result}");
                Ok(())
            };
            if let Err(error) = operation() {
                eprintln!("Wayback replay failed: {error:#}");
                std::process::exit(1);
            }
        }
        Commands::RequesterSession {
            base_url,
            write_journal,
            ..
        } => {
            if let Err(error) = requester::run(
                base_url,
                write_journal.as_deref().map(Path::new),
                configure_requester,
            ) {
                eprintln!("Requester session failed: {error}");
                std::process::exit(1);
            }
        }
        Commands::FetchRequestPage {
            request_id,
            base_url,
            db: _,
            authority_api,
            receipt,
            result_file,
            raw_file,
            wacz,
            archive_link,
            shared_rate_limit_db,
            rate_limit_name,
            minimum_interval_seconds,
        } => {
            if *request_id <= 0 {
                eprintln!("request ID must be positive");
                std::process::exit(2);
            }
            let provided = [receipt, result_file, raw_file]
                .iter()
                .filter(|item| item.is_some())
                .count();
            if provided != 0 && provided != 3 {
                eprintln!("--receipt, --result-file and --raw-file must be used together");
                std::process::exit(2);
            }
            if *authority_api && provided != 3 {
                eprintln!("--authority-api requires --receipt, --result-file and --raw-file");
                std::process::exit(2);
            }
            let authority_key = if *authority_api {
                match std::env::var("FYI_ALAVETELI_AUTHORITY_KEY") {
                    Ok(key)
                        if !key.is_empty()
                            && key.trim() == key
                            && !key.chars().any(char::is_control) =>
                    {
                        Some(key)
                    }
                    _ => {
                        eprintln!("--authority-api requires a valid FYI_ALAVETELI_AUTHORITY_KEY");
                        std::process::exit(2);
                    }
                }
            } else {
                None
            };
            if let (Some(receipt), Some(result), Some(raw)) = (
                receipt.as_deref(),
                result_file.as_deref(),
                raw_file.as_deref(),
            ) {
                let paths = [Path::new(receipt), Path::new(result), Path::new(raw)];
                if paths[0] == paths[1] || paths[0] == paths[2] || paths[1] == paths[2] {
                    eprintln!("receipt, raw and normalized result output paths must be distinct");
                    std::process::exit(2);
                }
                if shared_rate_limit_db
                    .as_deref()
                    .is_some_and(|db| paths.contains(&Path::new(db)))
                {
                    eprintln!("shared pacing database and evidence output paths must be distinct");
                    std::process::exit(2);
                }
                if shared_rate_limit_db
                    .as_deref()
                    .is_some_and(|db| db.starts_with("sqlite:"))
                {
                    eprintln!(
                        "request receipt evidence requires a filesystem pacing database path"
                    );
                    std::process::exit(2);
                }
                let evidence_paths = fyi_core::sync::SyncPullEvidencePaths {
                    raw: Path::new(raw),
                    result: Path::new(result),
                    receipt: Path::new(receipt),
                };
                if let Err(error) = fyi_core::sync::preflight_sync_pull_evidence(
                    &evidence_paths,
                    shared_rate_limit_db.as_deref().map(Path::new),
                ) {
                    eprintln!("Invalid acquisition evidence paths: {error}");
                    std::process::exit(2);
                }
                if let (Some(wacz), Some(link)) = (wacz.as_deref(), archive_link.as_deref()) {
                    if let Err(error) = preflight_archive_paths(
                        wacz,
                        link,
                        &evidence_paths,
                        shared_rate_limit_db.as_deref(),
                    ) {
                        eprintln!("Invalid archive evidence paths: {error}");
                        std::process::exit(2);
                    }
                }
            }
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let runtime = Runtime::new()?;
                let mut client = configure(fyi_core::sync::RequestEvidenceClient::new(base_url)?);
                if let Some(db_path) = shared_rate_limit_db {
                    create_database_file(db_path)?;
                    let pool = if receipt.is_some() {
                        runtime.block_on(DbPool::new_file(Path::new(db_path)))?
                    } else {
                        runtime.block_on(DbPool::new(&sqlite_url(db_path)))?
                    };
                    client = client.with_shared_pacing(
                        pool,
                        rate_limit_name.as_deref().unwrap_or("archive-discovery"),
                        minimum_interval_seconds.unwrap_or(std::time::Duration::from_secs(2)),
                    );
                }
                let request = if let (Some(receipt), Some(result), Some(raw)) = (
                    receipt.as_deref(),
                    result_file.as_deref(),
                    raw_file.as_deref(),
                ) {
                    let paths = fyi_core::sync::SyncPullEvidencePaths {
                        raw: Path::new(raw),
                        result: Path::new(result),
                        receipt: Path::new(receipt),
                    };
                    let archive = match (wacz.as_deref(), archive_link.as_deref()) {
                        (Some(wacz), Some(link)) => {
                            Some(fyi_core::source_archive::SourceArchivePaths {
                                wacz: Path::new(wacz),
                                link: Path::new(link),
                            })
                        }
                        (None, None) => None,
                        _ => return Err("WACZ and archive link must be supplied together".into()),
                    };
                    match (authority_key.as_deref(), archive.as_ref()) {
                        (Some(key), Some(archive)) => runtime.block_on(
                            client.fetch_upstream_authority_request_with_archive(
                                i64::from(*request_id),
                                key,
                                &paths,
                                archive,
                            ),
                        )?,
                        (Some(key), None) => {
                            runtime.block_on(client.fetch_upstream_authority_request(
                                i64::from(*request_id),
                                key,
                                &paths,
                            ))?
                        }
                        (None, Some(archive)) => runtime.block_on(client.fetch_with_archive(
                            i64::from(*request_id),
                            &paths,
                            archive,
                        ))?,
                        (None, None) => {
                            runtime.block_on(client.fetch(i64::from(*request_id), &paths))?
                        }
                    }
                } else {
                    runtime
                        .block_on(client.fetch_evidence(i64::from(*request_id)))?
                        .request
                };
                println!("{}", serde_json::to_string_pretty(&request)?);
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Failed to acquire request with evidence: {error}");
                std::process::exit(1);
            }
        }
        Commands::FetchSourceResource {
            path,
            kind,
            base_url,
            raw_file,
            result_file,
            receipt,
            wacz,
            archive_link,
            max_response_bytes,
            shared_rate_limit_db,
            rate_limit_name,
            minimum_interval_seconds,
        } => {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let runtime = Runtime::new()?;
                let mut client = configure_resource(
                    fyi_core::sync::SourceResourceEvidenceClient::new(base_url)?,
                );
                if let Some(limit) = max_response_bytes {
                    client = client.with_max_response_bytes(*limit);
                }
                let kind = match kind.as_str() {
                    "request-json" => fyi_core::sync::SourceResourceKind::RequestJson,
                    "request-page" => fyi_core::sync::SourceResourceKind::RequestPage,
                    "attachment" => fyi_core::sync::SourceResourceKind::Attachment,
                    "authority-feed" => fyi_core::sync::SourceResourceKind::AuthorityFeed,
                    _ => return Err("unsupported source resource kind".into()),
                };
                client.validate_path(path, kind)?;
                if shared_rate_limit_db
                    .as_deref()
                    .is_some_and(|db| db.starts_with("sqlite:"))
                {
                    return Err(
                        "resource evidence requires a filesystem pacing database path".into(),
                    );
                }
                let paths = fyi_core::sync::SyncPullEvidencePaths {
                    raw: Path::new(raw_file),
                    result: Path::new(result_file),
                    receipt: Path::new(receipt),
                };
                fyi_core::sync::preflight_sync_pull_evidence(
                    &paths,
                    shared_rate_limit_db.as_deref().map(Path::new),
                )?;
                preflight_archive_paths(
                    wacz,
                    archive_link,
                    &paths,
                    shared_rate_limit_db.as_deref(),
                )?;
                if let Some(db) = shared_rate_limit_db {
                    create_database_file(db)?;
                    let pool = runtime.block_on(DbPool::new_file(Path::new(db)))?;
                    client = client.with_shared_pacing(
                        pool,
                        rate_limit_name.as_deref().unwrap_or("archive-discovery"),
                        minimum_interval_seconds.unwrap_or(std::time::Duration::from_secs(2)),
                    );
                }
                let archive = fyi_core::source_archive::SourceArchivePaths {
                    wacz: Path::new(wacz),
                    link: Path::new(archive_link),
                };
                runtime.block_on(client.fetch(path, kind, &paths, &archive))?;
                println!("{}", std::fs::read_to_string(result_file)?);
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Failed to acquire source resource: {error}");
                std::process::exit(1);
            }
        }
        Commands::RateLimitStatus { db, name, output } => {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let runtime = Runtime::new()?;
                let snapshot = runtime.block_on(fyi_core::shared_pacing::read_status_file(
                    Path::new(db),
                    name,
                ))?;
                if let Some(path) = output {
                    let bytes = format!("{}\n", serde_json::to_string_pretty(&snapshot)?);
                    fyi_core::acquisition_receipts::write_evidence_bytes_atomic(
                        Path::new(path),
                        bytes.as_bytes(),
                    )?;
                    println!("{path}");
                } else {
                    print_json_value(&snapshot)?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Unable to read shared pacing state: {error}");
                std::process::exit(1);
            }
        }
        Commands::AttentionReport { .. } => unsupported_command("attention-report"),
        Commands::Handover { .. } => unsupported_command("handover"),
        Commands::Dashboard { .. } => unsupported_command("dashboard"),
        Commands::RunCycle { .. } => unsupported_command("run-cycle"),
        Commands::Scheduler { .. } => unsupported_command("scheduler"),
        Commands::Serve { .. } => unsupported_command("serve"),
        Commands::ExportRequest { .. } => unsupported_command("export-request"),
        Commands::FollowUpDraft { .. } => unsupported_command("follow-up-draft"),
        Commands::AttachmentManifest { .. } => unsupported_command("attachment-manifest"),
        Commands::AttachmentManifestCsv { .. } => unsupported_command("attachment-manifest-csv"),
        Commands::FollowUpVariants { .. } => unsupported_command("follow-up-variants"),
        Commands::FollowUpPack { .. } => unsupported_command("follow-up-pack"),
        Commands::TriageReport { .. } => unsupported_command("triage-report"),
        Commands::ResponseAnalysis { .. } => unsupported_command("response-analysis"),
        Commands::NextBestAction { .. } => unsupported_command("next-best-action"),
        Commands::CorrespondencePack { .. } => unsupported_command("correspondence-pack"),
        Commands::ExportBundle { .. } => unsupported_command("export-bundle"),
        Commands::ExportProcessEvents {
            derived_dir,
            output,
            captured_at,
            checkpoint,
            attachments_output,
            legacy_checkpoint,
            legacy_events,
        } => {
            let derived_dir = Path::new(derived_dir);
            let output = Path::new(output);
            let attachments_output = attachments_output.as_deref().map(Path::new);
            let result = match (legacy_checkpoint, legacy_events, checkpoint) {
                (Some(legacy_checkpoint), Some(legacy_events), Some(checkpoint)) => {
                    migrate_legacy_process_checkpoint(
                        derived_dir,
                        output,
                        captured_at,
                        Path::new(checkpoint),
                        attachments_output,
                        Path::new(legacy_checkpoint),
                        Path::new(legacy_events),
                    )
                }
                _ => export_process_events(
                    derived_dir,
                    output,
                    captured_at,
                    checkpoint.as_deref().map(Path::new),
                    attachments_output,
                ),
            };
            match result {
                Ok(summary) => println!(
                    "{}",
                    serde_json::to_string_pretty(&summary)
                        .expect("process-event summary is serializable")
                ),
                Err(error) => {
                    eprintln!("Process-event export failed: {error}");
                    std::process::exit(1);
                }
            }
        }
        Commands::ShowSettings { .. } => unsupported_command("show-settings"),
        Commands::PrivacyAudit { .. } => unsupported_command("privacy-audit"),
        Commands::Mfa { command } => {
            if let Err(error) = handle_mfa_command(command) {
                eprintln!("MFA command failed: {error}");
                std::process::exit(1);
            }
        }
        Commands::Sync { command } => {
            if let Err(error) = handle_sync_command(command, args.output_format) {
                let message = format_sync_error(&error, args.output_format);
                if args.output_format == OutputFormat::Json {
                    println!("{message}");
                } else {
                    eprintln!("{message}");
                }
                std::process::exit(1);
            }
        }
        Commands::Deadline { command } => {
            if let Err(error) = handle_deadline_command(command) {
                eprintln!("Deadline command failed: {error}");
                std::process::exit(1);
            }
        }
        Commands::Search { command } => {
            if let Err(error) = handle_search_command(command) {
                eprintln!("Search command failed: {error}");
                std::process::exit(1);
            }
        }
        Commands::Federation { command } => {
            if let Err(error) = handle_federation_command(command) {
                eprintln!("Federation command failed: {error}");
                std::process::exit(1);
            }
        }
        Commands::Provenance { command } => {
            if let Err(error) = handle_provenance_command(command) {
                eprintln!("Provenance command failed: {error}");
                std::process::exit(1);
            }
        }
        Commands::VerifyAcquisitionReceipt {
            path,
            result_file,
            raw_file,
            responses_dir,
            wacz,
            archive_link,
        } => {
            let result = std::fs::File::open(path)
                .map_err(|error| format!("reading receipt failed: {error}"))
                .and_then(|file| {
                    fyi_core::receipt_wire::read_receipt(file).map_err(|error| format!("{error:#}"))
                })
                .and_then(|receipt| {
                    if let Some(saved_result) = result_file {
                        let bytes = std::fs::read(saved_result).map_err(|error| {
                            format!("reading result projection failed: {error}")
                        })?;
                        fyi_core::acquisition_receipts::verify_receipt_result_bytes(
                            &receipt, &bytes,
                        )
                        .map_err(|error| error.to_string())?;
                    }
                    if let Some(raw_body) = raw_file {
                        let bytes = std::fs::read(raw_body)
                            .map_err(|error| format!("reading raw HTTP body failed: {error}"))?;
                        let verify = if receipt["command"] == "sync-pull-feed" {
                            fyi_core::acquisition_receipts::verify_receipt_concatenated_raw_bytes
                        } else {
                            fyi_core::acquisition_receipts::verify_receipt_raw_bytes
                        };
                        verify(&receipt, &bytes).map_err(|error| error.to_string())?;
                    }
                    if let Some(directory) = responses_dir {
                        fyi_core::internet_archive_replay::verify_replay_response_files(
                            &receipt,
                            Path::new(directory),
                        )
                        .map_err(|error| error.to_string())?;
                    }
                    match (wacz, archive_link) {
                        (Some(wacz), Some(link)) => {
                            let verify = if receipt["command"] == "internet-archive-replay" {
                                fyi_core::internet_archive_replay::verify_replay_archive
                            } else {
                                fyi_core::source_archive::verify_source_archive
                            };
                            verify(&receipt, Path::new(wacz), Path::new(link))
                                .map_err(|error| error.to_string())?;
                        }
                        (None, None) => {}
                        _ => return Err("WACZ and archive link must be supplied together".into()),
                    }
                    Ok(())
                });
            match result {
                Ok(()) => println!("Acquisition receipt verified"),
                Err(error) => {
                    eprintln!("Acquisition receipt verification failed: {error}");
                    std::process::exit(1);
                }
            }
        }
        Commands::McpServer => unsupported_command("mcp-server (use the separate fyi-mcp binary)"),
        Commands::Tui => unreachable!("TUI dispatch precedes diagnostics initialization"),
    }
}

fn unsupported_command(command: &str) -> ! {
    eprintln!("{command} is not yet implemented in the Rust CLI");
    std::process::exit(1);
}

fn parse_interval(value: &str) -> Result<std::time::Duration, String> {
    let seconds = value
        .parse::<f64>()
        .map_err(|_| "interval must be numeric")?;
    std::time::Duration::try_from_secs_f64(seconds)
        .map_err(|_| "interval must be finite, nonnegative and representable".to_owned())
}

fn parse_ymd(value: &str) -> Result<Date, String> {
    Date::parse(value, format_description!("[year]-[month]-[day]"))
        .map_err(|e| format!("invalid date '{value}' (expected YYYY-MM-DD): {e}"))
}

fn print_json_value(value: &impl serde::Serialize) -> Result<(), Box<dyn std::error::Error>> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn sample_search_index() -> InMemorySearchIndex {
    let mut index = InMemorySearchIndex::new();
    index.index_document(SearchDocument {
        id: "1".into(),
        title: "Budget procurement contracts".into(),
        body: "Request for copies of all procurement contracts awarded in 2024.".into(),
    });
    index.index_document(SearchDocument {
        id: "2".into(),
        title: "Police body camera policy".into(),
        body: "Please provide the operational policy for body-worn cameras.".into(),
    });
    index.index_document(SearchDocument {
        id: "3".into(),
        title: "Hospital waiting times".into(),
        body: "Monthly waiting list statistics for elective surgery.".into(),
    });
    index
}

fn handle_deadline_command(command: &DeadlineCommand) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        DeadlineCommand::Compute {
            start,
            days,
            calendar,
        } => {
            let start_date = parse_ymd(start)?;
            let rule = if *calendar {
                WorkingDayRule::CalendarDays
            } else {
                WorkingDayRule::WeekdaysOnly
            };
            let input = DeadlineInput::new(start_date, *days).with_rule(rule);
            let deadline = calculate_deadline(&input);
            print_json_value(&deadline)?;
        }
        DeadlineCommand::Evaluate { due, as_of } => {
            let due_date = parse_ymd(due)?;
            let as_of_date = parse_ymd(as_of)?;
            // Minimal deadline shell: evaluation only needs due_date + working-day rule.
            let deadline = StatutoryDeadline {
                start_date: due_date,
                due_date,
                statutory_deadline_days: 0,
                working_day_rule: WorkingDayRule::WeekdaysOnly,
                instance_id: None,
            };
            let status = evaluate_overdue(&deadline, as_of_date);
            print_json_value(&status)?;
        }
    }
    Ok(())
}

fn handle_search_command(command: &SearchCommand) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        SearchCommand::Query { query, limit } => {
            let index = sample_search_index();
            let hits = index.search(query, *limit);
            print_json_value(&serde_json::json!({
                "query": query,
                "document_count": index.document_count(),
                "hits": hits,
            }))?;
        }
    }
    Ok(())
}

fn handle_federation_command(
    command: &FederationCommand,
) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        FederationCommand::List => {
            let summaries = list_federated_summaries()?;
            print_json_value(&summaries)?;
        }
    }
    Ok(())
}

fn handle_provenance_command(
    command: &ProvenanceCommand,
) -> Result<(), Box<dyn std::error::Error>> {
    let payloads: &[&[u8]] = &[b"sample-payload-a", b"sample-payload-b"];
    let mut chain = vec![append_record(
        &[],
        "2026-07-01T00:00:00Z",
        "demo/doc-a.pdf",
        payloads[0],
    )];
    chain.push(append_record(
        &chain,
        "2026-07-02T00:00:00Z",
        "demo/doc-b.pdf",
        payloads[1],
    ));

    match command {
        ProvenanceCommand::Verify => {
            let chain_ok = verify_chain(&chain).is_ok();
            let payloads_ok = verify_chain_with_payloads(&chain, payloads).is_ok();
            print_json_value(&serde_json::json!({
                "ok": chain_ok && payloads_ok,
                "chain_ok": chain_ok,
                "payloads_ok": payloads_ok,
                "records": chain.len(),
                "chain": chain,
            }))?;
        }
        ProvenanceCommand::AppendDemo => {
            let chain_ok = verify_chain(&chain).is_ok();
            print_json_value(&serde_json::json!({
                "ok": chain_ok,
                "records": chain.len(),
                "chain": chain,
            }))?;
        }
    }
    Ok(())
}

fn handle_mfa_command(command: &MfaCommand) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        MfaCommand::Setup {
            account,
            issuer,
            service,
        } => {
            let store = KeyringStore::new(service);
            let secret = generate_totp_secret()?;
            store.store_totp_secret(account, &secret)?;
            let uri = build_provisioning_uri(issuer, account, &secret)?;
            println!("MFA configured for {account}");
            println!("{uri}");
            println!("{}", render_provisioning_qr_ascii(&uri)?);
        }
        MfaCommand::Verify {
            account,
            code,
            timestamp,
            service,
        } => {
            let store = KeyringStore::new(service);
            let timestamp = match timestamp {
                Some(timestamp) => *timestamp,
                None => SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            };
            if store.verify_mfa_code(account, code, timestamp, 1)? {
                println!("MFA verified for {account}");
            } else {
                println!("MFA verification failed for {account}");
                std::process::exit(2);
            }
        }
        MfaCommand::Status { service } => {
            let store = KeyringStore::new(service);
            let accounts = store.list_totp_secrets()?;
            if accounts.is_empty() {
                println!("No MFA accounts configured");
            } else {
                for account in accounts {
                    println!("{account}");
                }
            }
        }
        MfaCommand::Remove { account, service } => {
            let store = KeyringStore::new(service);
            store.delete_totp_secret(account)?;
            println!("MFA removed for {account}");
        }
    }

    Ok(())
}

fn preflight_archive_paths(
    wacz: &str,
    link: &str,
    paths: &fyi_core::sync::SyncPullEvidencePaths<'_>,
    database: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let archive = fyi_core::source_archive::SourceArchivePaths {
        wacz: Path::new(wacz),
        link: Path::new(link),
    };
    let mut protected = vec![paths.raw, paths.result, paths.receipt];
    let sidecars: Vec<std::path::PathBuf> = database
        .map(|db| {
            ["-wal", "-shm", "-journal"]
                .into_iter()
                .map(|suffix| {
                    let mut path = std::ffi::OsString::from(db);
                    path.push(suffix);
                    std::path::PathBuf::from(path)
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(db) = database {
        protected.push(Path::new(db));
    }
    protected.extend(sidecars.iter().map(std::path::PathBuf::as_path));
    fyi_core::source_archive::preflight_source_archive(&archive, &protected)?;
    Ok(())
}

fn handle_sync_command(
    command: &SyncCommand,
    output_format: OutputFormat,
) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        SyncCommand::Push {
            receipt: Some(_), ..
        } => {
            return Err("sync receipt transport evidence is unavailable for push".into());
        }
        SyncCommand::Pull {
            receipt,
            raw_file,
            result_file,
            db,
            wacz,
            archive_link,
            ..
        } => {
            let count = [receipt, raw_file, result_file]
                .iter()
                .filter(|value| value.is_some())
                .count();
            if count != 0 && count != 3 {
                return Err("sync receipt transport evidence requires --receipt, --raw-file and --result-file together".into());
            }
            if let (Some(receipt), Some(raw), Some(result)) = (receipt, raw_file, result_file) {
                if db.starts_with("sqlite:") {
                    return Err("sync pull evidence requires a filesystem database path".into());
                }
                let paths = fyi_core::sync::SyncPullEvidencePaths {
                    raw: Path::new(raw),
                    result: Path::new(result),
                    receipt: Path::new(receipt),
                };
                fyi_core::sync::preflight_sync_pull_evidence(&paths, Some(Path::new(db)))?;
                if let (Some(wacz), Some(link)) = (wacz, archive_link) {
                    preflight_archive_paths(wacz, link, &paths, Some(db))?;
                }
            }
        }
        _ => {}
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    match command {
        SyncCommand::Status { request_id, db } => runtime.block_on(async {
            let pool = DbPool::new(&sqlite_url(db)).await?;
            pool.run_migrations().await?;
            let global = pool.get_global_sync_status().await?;

            if let Some(request_id) = request_id {
                let metadata = pool.get_request_sync_metadata(*request_id).await?;
                print_request_sync_status(*request_id, metadata, output_format)?;
            } else {
                print_global_sync_status(&global, output_format)?;
            }

            Ok(())
        }),
        SyncCommand::Pull {
            base_url,
            feed_url,
            interval_seconds,
            db,
            receipt,
            raw_file,
            result_file,
            wacz,
            archive_link,
        } => runtime.block_on(async {
            let evidence_client = if receipt.is_some() {
                let client = fyi_core::sync::SyncPullEvidenceClient::new(base_url)?;
                if let Some(feed_url) = feed_url {
                    client.validate_feed_url(feed_url)?;
                }
                Some(client)
            } else {
                None
            };
            let pool = if receipt.is_some() {
                DbPool::new_file(Path::new(db)).await?
            } else {
                DbPool::new(&sqlite_url(db)).await?
            };
            pool.run_migrations().await?;
            let config = SyncConfig {
                pull_interval: std::time::Duration::from_secs((*interval_seconds).max(1)),
                ..SyncConfig::default()
            };

            if let (Some(receipt), Some(raw), Some(result)) = (receipt, raw_file, result_file) {
                let client = evidence_client.expect("receipt options were preflighted");
                let paths = fyi_core::sync::SyncPullEvidencePaths {
                    raw: Path::new(raw), result: Path::new(result), receipt: Path::new(receipt),
                };
                let archive = match (wacz.as_deref(), archive_link.as_deref()) {
                    (Some(wacz), Some(link)) => Some(fyi_core::source_archive::SourceArchivePaths {
                        wacz: Path::new(wacz), link: Path::new(link),
                    }),
                    (None, None) => None,
                    _ => return Err("WACZ and archive link must be supplied together".into()),
                };
                if let Some(feed_url) = feed_url {
                    let outcome = match archive.as_ref() {
                        Some(archive) => client.pull_feed_with_archive(&pool, feed_url, &paths, archive).await,
                        None => client.pull_feed(&pool, feed_url, &paths).await,
                    };
                    let reports = outcome.map_err(|_| {
                        "sync feed pull failed; inspect any saved evidence and database state"
                    })?;
                    print_pull_reports(&reports, &config, output_format)?;
                    return Ok(());
                }
                let outcome = match archive.as_ref() {
                    Some(archive) => client.pull_with_archive(&pool, &paths, archive).await,
                    None => client.pull(&pool, &paths).await,
                };
                let report = outcome.map_err(|_| {
                    "sync pull failed; database may be partially updated; inspect any saved evidence"
                })?;
                print_pull_reports(&[report], &config, output_format)?;
                return Ok(());
            }
            let client = SyncClient::new(base_url)?;
            let mut reports = vec![client.pull_incremental(&pool).await?];
            if let Some(feed_url) = feed_url {
                reports.push(client.pull_feed(&pool, feed_url).await?);
            }
            print_pull_reports(&reports, &config, output_format)?;

            Ok(())
        }),
        SyncCommand::Push {
            base_url,
            max_retries,
            db,
            receipt: _,
        } => runtime.block_on(async {
            let pool = DbPool::new(&sqlite_url(db)).await?;
            pool.run_migrations().await?;
            let client = SyncClient::new(base_url)?;
            let config = SyncConfig {
                push_max_retries: (*max_retries).max(1),
                ..SyncConfig::default()
            };
            let report = client.push_dirty_with_config(&pool, &config).await?;
            let queue_depth = pool.get_outgoing_queue_depth().await?;
            print_push_report(&report, &queue_depth, output_format)?;

            Ok(())
        }),
        SyncCommand::Conflicts { db } => runtime.block_on(async {
            let pool = DbPool::new(&sqlite_url(db)).await?;
            pool.run_migrations().await?;
            let conflicts = pool.list_conflicted_requests(500).await?;
            match output_format {
                OutputFormat::Text => {
                    if conflicts.is_empty() {
                        println!("No sync conflicts");
                    } else {
                        for request in conflicts {
                            println!(
                                "{}\t{}\t{}",
                                request.id,
                                request.status.as_deref().unwrap_or("unknown"),
                                request.title
                            );
                        }
                    }
                }
                OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&conflicts)?),
            }
            Ok(())
        }),
        SyncCommand::ResolveConflict {
            request_id,
            mark_clean,
            db,
        } => runtime.block_on(async {
            let pool = DbPool::new(&sqlite_url(db)).await?;
            pool.run_migrations().await?;
            let resolved = pool
                .resolve_request_conflict(*request_id, *mark_clean)
                .await?;
            match output_format {
                OutputFormat::Text => {
                    println!("Conflict {} resolved: {}", request_id, resolved);
                }
                OutputFormat::Json => println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "request_id": request_id,
                        "resolved": resolved,
                        "sync_status": if *mark_clean { "clean" } else { "dirty" }
                    }))?
                ),
            }
            Ok(())
        }),
    }
}

fn print_global_sync_status(
    status: &GlobalSyncStatus,
    output_format: OutputFormat,
) -> Result<(), Box<dyn std::error::Error>> {
    match output_format {
        OutputFormat::Text => {
            println!("Sync status");
            println!("Total tracked: {}", status.total);
            println!("Clean: {}", status.clean);
            println!("Dirty: {}", status.dirty);
            println!("Pending: {}", status.pending);
            println!("Conflicts: {}", status.conflict);
        }
        OutputFormat::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "total": status.total,
                    "clean": status.clean,
                    "dirty": status.dirty,
                    "pending": status.pending,
                    "conflict": status.conflict
                }))?
            );
        }
    }
    Ok(())
}

fn format_sync_error(error: &dyn std::fmt::Display, output_format: OutputFormat) -> String {
    match output_format {
        OutputFormat::Text => format!("Sync command failed: {error}"),
        OutputFormat::Json => serde_json::json!({
            "error": {
                "kind": "sync",
                "message": error.to_string()
            }
        })
        .to_string(),
    }
}

fn print_request_sync_status(
    request_id: i64,
    metadata: Option<fyi_core::db::RequestSyncMetadata>,
    output_format: OutputFormat,
) -> Result<(), Box<dyn std::error::Error>> {
    match output_format {
        OutputFormat::Text => {
            if let Some(metadata) = metadata {
                println!("Request {request_id} sync status");
                println!("Status: {}", metadata.sync_status.as_str());
                println!(
                    "Last synced: {}",
                    metadata.last_synced_at.as_deref().unwrap_or("never")
                );
                println!(
                    "Remote updated: {}",
                    metadata.remote_updated_at.as_deref().unwrap_or("unknown")
                );
                println!("Local updated: {}", metadata.local_updated_at);
                println!("Conflict version: {}", metadata.conflict_version);
            } else {
                println!("Request {request_id} has no sync metadata");
            }
        }
        OutputFormat::Json => {
            let payload = metadata
                .map(|metadata| {
                    serde_json::json!({
                        "request_id": metadata.request_id,
                        "sync_status": metadata.sync_status.as_str(),
                        "last_synced_at": metadata.last_synced_at,
                        "remote_updated_at": metadata.remote_updated_at,
                        "local_updated_at": metadata.local_updated_at,
                        "conflict_version": metadata.conflict_version
                    })
                })
                .unwrap_or_else(|| {
                    serde_json::json!({
                        "request_id": request_id,
                        "sync_status": null
                    })
                });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
    }
    Ok(())
}

fn print_pull_reports(
    reports: &[PullReport],
    config: &SyncConfig,
    output_format: OutputFormat,
) -> Result<(), Box<dyn std::error::Error>> {
    match output_format {
        OutputFormat::Text => {
            println!("Pull interval: {}s", config.pull_interval.as_secs().max(1));
            for report in reports {
                println!(
                    "{} pull: fetched {}, applied {}",
                    report.source, report.fetched, report.applied
                );
            }
        }
        OutputFormat::Json => {
            let reports = reports
                .iter()
                .map(|report| {
                    serde_json::json!({
                        "source": report.source,
                        "fetched": report.fetched,
                        "applied": report.applied
                    })
                })
                .collect::<Vec<_>>();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "pull_interval_seconds": config.pull_interval.as_secs().max(1),
                    "reports": reports
                }))?
            );
        }
    }
    Ok(())
}

fn print_push_report(
    report: &PushReport,
    queue_depth: &fyi_core::db::OutgoingQueueDepth,
    output_format: OutputFormat,
) -> Result<(), Box<dyn std::error::Error>> {
    match output_format {
        OutputFormat::Text => {
            println!(
                "Push: queued {}, submitted {}, failed {}",
                report.queued, report.submitted, report.failed
            );
            println!(
                "Queue depth: pending {}, submitted {}, failed {}",
                queue_depth.pending, queue_depth.submitted, queue_depth.failed
            );
        }
        OutputFormat::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "queued": report.queued,
                    "submitted": report.submitted,
                    "failed": report.failed,
                    "queue_depth": {
                        "pending": queue_depth.pending,
                        "submitted": queue_depth.submitted,
                        "failed": queue_depth.failed
                    }
                }))?
            );
        }
    }
    Ok(())
}

fn sqlite_url(db: &str) -> String {
    if db.starts_with("sqlite:") {
        db.to_string()
    } else {
        format!("sqlite://{}?mode=rwc", db.replace('\\', "/"))
    }
}

fn create_database_file(db: &str) -> std::io::Result<()> {
    let path = Path::new(db);
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_error_text_format_is_operator_readable() {
        let error = std::io::Error::other("HTTP 503 server error");
        assert_eq!(
            format_sync_error(&error, OutputFormat::Text),
            "Sync command failed: HTTP 503 server error"
        );
    }

    #[test]
    fn sync_error_json_format_is_machine_readable() {
        let error = std::io::Error::other("HTTP 429 rate limited");
        let output = format_sync_error(&error, OutputFormat::Json);
        let value: serde_json::Value = serde_json::from_str(&output).unwrap();

        assert_eq!(value["error"]["kind"], "sync");
        assert_eq!(value["error"]["message"], "HTTP 429 rate limited");
    }

    #[test]
    fn test_parse_init_db() {
        let args = Cli::try_parse_from(["fyi-cli", "init-db", "--db", "test.db"]).unwrap();
        assert_eq!(args.db, "test.db");
        match args.command {
            Commands::InitDb { db, migrate_legacy } => {
                assert!(!migrate_legacy);
                assert_eq!(db, "test.db");
            }
            _ => panic!("Expected InitDb command"),
        }
    }

    #[test]
    fn test_parse_register_request() {
        let args = Cli::try_parse_from([
            "fyi-cli",
            "register-request",
            "slug-name",
            "Req Title",
            "Req Body",
            "--tags",
            "tag1,tag2",
            "--status",
            "sent",
            "--fyi-request-id",
            "123",
        ])
        .unwrap();

        match args.command {
            Commands::RegisterRequest {
                authority_slug,
                title,
                body,
                tags,
                status,
                fyi_request_id,
                ..
            } => {
                assert_eq!(authority_slug, "slug-name");
                assert_eq!(title, "Req Title");
                assert_eq!(body, "Req Body");
                assert_eq!(tags, Some("tag1,tag2".to_string()));
                assert_eq!(status, "sent");
                assert_eq!(fyi_request_id, Some(123));
            }
            _ => panic!("Expected RegisterRequest command"),
        }
    }

    #[test]
    fn test_parse_serve() {
        let args =
            Cli::try_parse_from(["fyi-cli", "serve", "--host", "127.0.0.1", "--port", "9000"])
                .unwrap();

        match args.command {
            Commands::Serve { host, port, .. } => {
                assert_eq!(host, Some("127.0.0.1".to_string()));
                assert_eq!(port, 9000);
            }
            _ => panic!("Expected Serve command"),
        }
    }

    #[test]
    fn test_parse_mcp_server_and_tui() {
        let args = Cli::try_parse_from(["fyi-cli", "mcp-server"]).unwrap();
        assert_eq!(args.command, Commands::McpServer);

        let args = Cli::try_parse_from(["fyi-cli", "tui"]).unwrap();
        assert_eq!(args.command, Commands::Tui);
    }

    #[test]
    fn test_parse_sync_status() {
        let args = Cli::try_parse_from([
            "fyi-cli",
            "--output-format",
            "json",
            "sync",
            "status",
            "--request-id",
            "42",
            "--db",
            "test.db",
        ])
        .unwrap();

        assert_eq!(args.output_format, OutputFormat::Json);
        assert_eq!(
            args.command,
            Commands::Sync {
                command: SyncCommand::Status {
                    request_id: Some(42),
                    db: "test.db".to_string(),
                }
            }
        );
    }

    #[test]
    fn test_parse_sync_pull() {
        let args = Cli::try_parse_from([
            "fyi-cli",
            "sync",
            "pull",
            "--base-url",
            "https://example.org",
            "--feed-url",
            "https://example.org/feed.atom",
            "--interval-seconds",
            "60",
            "--db",
            "test.db",
        ])
        .unwrap();

        assert_eq!(
            args.command,
            Commands::Sync {
                command: SyncCommand::Pull {
                    base_url: "https://example.org".to_string(),
                    feed_url: Some("https://example.org/feed.atom".to_string()),
                    interval_seconds: 60,
                    db: "test.db".to_string(),
                    receipt: None,
                    raw_file: None,
                    result_file: None,
                    wacz: None,
                    archive_link: None,
                }
            }
        );
    }

    #[test]
    fn test_parse_sync_push() {
        let args = Cli::try_parse_from([
            "fyi-cli",
            "sync",
            "push",
            "--base-url",
            "https://example.org",
            "--max-retries",
            "2",
            "--db",
            "test.db",
        ])
        .unwrap();

        assert_eq!(
            args.command,
            Commands::Sync {
                command: SyncCommand::Push {
                    base_url: "https://example.org".to_string(),
                    max_retries: 2,
                    db: "test.db".to_string(),
                    receipt: None,
                }
            }
        );
    }

    #[test]
    fn test_parse_sync_pull_and_push_with_receipt() {
        let pull = Cli::try_parse_from([
            "fyi-cli",
            "sync",
            "pull",
            "--receipt",
            "evidence/pull-receipt.json",
        ])
        .unwrap();
        assert_eq!(
            pull.command,
            Commands::Sync {
                command: SyncCommand::Pull {
                    base_url: "https://fyi.org.nz".to_string(),
                    feed_url: None,
                    interval_seconds: 300,
                    db: "fyi_system.db".to_string(),
                    receipt: Some("evidence/pull-receipt.json".to_string()),
                    raw_file: None,
                    result_file: None,
                    wacz: None,
                    archive_link: None,
                }
            }
        );

        let push = Cli::try_parse_from([
            "fyi-cli",
            "sync",
            "push",
            "--receipt",
            "evidence/push-receipt.json",
        ])
        .unwrap();
        assert_eq!(
            push.command,
            Commands::Sync {
                command: SyncCommand::Push {
                    base_url: "https://fyi.org.nz".to_string(),
                    max_retries: 3,
                    db: "fyi_system.db".to_string(),
                    receipt: Some("evidence/push-receipt.json".to_string()),
                }
            }
        );
    }

    #[test]
    fn test_parse_sync_conflict_commands() {
        let args =
            Cli::try_parse_from(["fyi-cli", "sync", "conflicts", "--db", "test.db"]).unwrap();
        assert_eq!(
            args.command,
            Commands::Sync {
                command: SyncCommand::Conflicts {
                    db: "test.db".to_string(),
                }
            }
        );

        let args = Cli::try_parse_from([
            "fyi-cli",
            "sync",
            "resolve-conflict",
            "42",
            "--mark-clean",
            "--db",
            "test.db",
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Commands::Sync {
                command: SyncCommand::ResolveConflict {
                    request_id: 42,
                    mark_clean: true,
                    db: "test.db".to_string(),
                }
            }
        );
    }

    #[test]
    fn test_parse_mfa_commands() {
        let args = Cli::try_parse_from(["fyi-cli", "mfa", "setup", "alice@example.org"]).unwrap();
        assert_eq!(
            args.command,
            Commands::Mfa {
                command: MfaCommand::Setup {
                    account: "alice@example.org".to_string(),
                    issuer: "FYI CLI".to_string(),
                    service: "fyi-cli".to_string(),
                }
            }
        );

        let args = Cli::try_parse_from([
            "fyi-cli",
            "mfa",
            "verify",
            "alice@example.org",
            "123456",
            "--timestamp",
            "1700000000",
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Commands::Mfa {
                command: MfaCommand::Verify {
                    account: "alice@example.org".to_string(),
                    code: "123456".to_string(),
                    timestamp: Some(1_700_000_000),
                    service: "fyi-cli".to_string(),
                }
            }
        );

        let args = Cli::try_parse_from(["fyi-cli", "mfa", "status"]).unwrap();
        assert_eq!(
            args.command,
            Commands::Mfa {
                command: MfaCommand::Status {
                    service: "fyi-cli".to_string(),
                }
            }
        );

        let args = Cli::try_parse_from(["fyi-cli", "mfa", "remove", "alice@example.org"]).unwrap();
        assert_eq!(
            args.command,
            Commands::Mfa {
                command: MfaCommand::Remove {
                    account: "alice@example.org".to_string(),
                    service: "fyi-cli".to_string(),
                }
            }
        );
    }

    #[test]
    fn test_parse_deadline_compute() {
        let args = Cli::try_parse_from([
            "fyi-cli",
            "deadline",
            "compute",
            "--start",
            "2026-07-03",
            "--days",
            "20",
            "--calendar",
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Commands::Deadline {
                command: DeadlineCommand::Compute {
                    start: "2026-07-03".to_string(),
                    days: 20,
                    calendar: true,
                }
            }
        );
    }

    #[test]
    fn test_parse_deadline_evaluate() {
        let args = Cli::try_parse_from([
            "fyi-cli",
            "deadline",
            "evaluate",
            "--due",
            "2026-07-31",
            "--as-of",
            "2026-08-05",
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Commands::Deadline {
                command: DeadlineCommand::Evaluate {
                    due: "2026-07-31".to_string(),
                    as_of: "2026-08-05".to_string(),
                }
            }
        );
    }

    #[test]
    fn test_parse_search_query() {
        let args =
            Cli::try_parse_from(["fyi-cli", "search", "query", "procurement", "--limit", "5"])
                .unwrap();
        assert_eq!(
            args.command,
            Commands::Search {
                command: SearchCommand::Query {
                    query: "procurement".to_string(),
                    limit: 5,
                }
            }
        );
    }

    #[test]
    fn test_parse_federation_list() {
        let args = Cli::try_parse_from(["fyi-cli", "federation", "list"]).unwrap();
        assert_eq!(
            args.command,
            Commands::Federation {
                command: FederationCommand::List
            }
        );
    }

    #[test]
    fn test_parse_provenance_commands() {
        let args = Cli::try_parse_from(["fyi-cli", "provenance", "verify"]).unwrap();
        assert_eq!(
            args.command,
            Commands::Provenance {
                command: ProvenanceCommand::Verify
            }
        );
        let args = Cli::try_parse_from(["fyi-cli", "provenance", "append-demo"]).unwrap();
        assert_eq!(
            args.command,
            Commands::Provenance {
                command: ProvenanceCommand::AppendDemo
            }
        );
    }

    #[test]
    fn test_parse_ymd_accepts_iso() {
        assert_eq!(
            parse_ymd("2026-07-03").unwrap(),
            time::macros::date!(2026 - 07 - 03)
        );
        assert!(parse_ymd("not-a-date").is_err());
    }

    #[test]
    fn test_sample_search_index_finds_procurement() {
        let index = sample_search_index();
        let hits = index.search("procurement", 5);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].id, "1");
    }

    #[test]
    fn rust_fetch_request_page_accepts_explicit_receipt_artifact_paths() {
        let parsed = Cli::try_parse_from([
            "fyi-cli",
            "fetch-request-page",
            "42",
            "--base-url",
            "https://example.test",
            "--receipt",
            "evidence/42-receipt.json",
            "--result-file",
            "evidence/42-result.json",
            "--raw-file",
            "evidence/42-response.bin",
        ])
        .unwrap();
        match parsed.command {
            Commands::FetchRequestPage {
                request_id,
                receipt,
                result_file,
                raw_file,
                ..
            } => {
                assert_eq!(request_id, 42);
                assert_eq!(receipt.as_deref(), Some("evidence/42-receipt.json"));
                assert_eq!(result_file.as_deref(), Some("evidence/42-result.json"));
                assert_eq!(raw_file.as_deref(), Some("evidence/42-response.bin"));
            }
            _ => panic!("Expected FetchRequestPage"),
        }
    }
}
