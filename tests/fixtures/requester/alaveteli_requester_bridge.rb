# Isolated test bridge to the pinned application's real Rack and mail paths.
require 'json'
require 'stringio'
require 'digest'
require 'securerandom'
require 'logger'
protocol = STDOUT.dup
$stdout = STDERR
require File.join(Dir.pwd, 'config/environment')
require 'rack/mock'
raise 'test mode required' unless Rails.env.test? && ActionMailer::Base.delivery_method == :test
config = ActiveRecord::Base.connection_db_config.configuration_hash
authenticator = ENV['FYI_REQUESTER_AUTHENTICATOR_FIXTURE'] == '1'
database = authenticator ? 'alaveteli_next_auth_fixture' : 'alaveteli_stock_fixture'
raise 'isolated database required' unless config[:database] == database &&
                                          config[:username] == 'fixture' &&
                                          config[:host] == ENV.fetch('FYI_MCP_STOCK_PG_SOCKET')
Rails.logger = Logger.new(File::NULL)
ActionController::Base.allow_forgery_protection = true
# The public GeoIP service is replaced by a fictional same-country input.
class AlaveteliGeoIP
  def self.country_code_from_ip(_ip)
    AlaveteliConfiguration.iso_country_code
  end
end
identity = ENV.fetch('FYI_REQUESTER_FIXTURE_EMAIL')
title = ENV.fetch('FYI_REQUESTER_FIXTURE_TITLE')
raise 'fictional email required' unless identity.end_with?('@example.invalid')
other_email = ENV.fetch('FYI_REQUESTER_FIXTURE_OTHER_EMAIL')
raise 'fictional email required' unless other_email.end_with?('@example.invalid')
if authenticator
  auth_user = User.new(name: 'Fictional Authenticator Requester', email: identity,
                       password: ENV.fetch('FYI_REQUESTER_FIXTURE_PASSWORD'),
                       password_confirmation: ENV.fetch('FYI_REQUESTER_FIXTURE_PASSWORD'),
                       email_confirmed: true)
  auth_user.otp_regenerate_secret
  auth_user.otp_counter = nil
  auth_user.otp_enabled = true
  auth_user.save!
else
  User.create!(name: 'Other Fictional Requester', email: other_email,
               password: ENV.fetch('FYI_REQUESTER_FIXTURE_PASSWORD'),
               password_confirmation: ENV.fetch('FYI_REQUESTER_FIXTURE_PASSWORD'), email_confirmed: true)
  body = PublicBody.find_or_create_by!(api_key: '<injected-at-runtime>') do |record|
    record.name = 'Fictional Records Office'
    record.short_name = 'Fictional Office'
    record.request_email = 'records@example.invalid'
    record.last_edit_editor = 'fixture'
    record.last_edit_comment = 'fixture'
  end
end
ActionMailer::Base.deliveries.clear
class FictionalMailFailure
  attr_reader :settings

  def initialize(settings = {})
    @settings = settings
  end

  def deliver!(_mail)
    raise IOError, 'fictional delivery failure'
  end
end
ActionMailer::Base.add_delivery_method(:fixture_failure, FictionalMailFailure)
requests = []
tamper_next = false
fail_next_delivery = false
csrf_rejections = 0
duplicate_request_rejections = 0

def current_user(identity)
  User.find_user_by_email(identity)
end

def current_request(identity, title)
  user = current_user(identity)
  user && InfoRequest.where(user_id: user.id, title: title).order(:id).last
end

begin
  STDIN.each_line do |line|
    input = JSON.parse(line)
    case input['control']
    when 'authenticator_code'
      raise 'authenticator fixture required' unless authenticator
      protocol.puts(JSON.generate(code: auth_user.reload.otp_code))
    when 'close_authenticator_account'
      raise 'authenticator fixture required' unless authenticator
      auth_user.update_columns(closed_at: Time.zone.now)
      protocol.puts(JSON.generate(closed: auth_user.reload.closed?))
    when 'authenticator_report'
      raise 'authenticator fixture required' unless authenticator
      challenge_posts = requests.count { |r| r == { method: 'POST', path: '/profile/sign_in/two_factor' } }
      protocol.puts(JSON.generate(code_used: auth_user.reload.otp_last_used_at.present?,
                                  challenge_posts: challenge_posts,
                                  test_mail: ActionMailer::Base.delivery_method == :test,
                                  mail_count: ActionMailer::Base.deliveries.count))
    when 'authority'
      protocol.puts(JSON.generate(slug: body.url_name))
    when 'confirmation'
      user = current_user(identity) or raise 'fictional user missing'
      redirect = PostRedirect.where(user_id: user.id).order(:id).last or raise 'confirmation missing'
      token = redirect.email_token
      found = ActionMailer::Base.deliveries.any? { |mail| mail.encoded.include?(token) }
      raise 'confirmation not intercepted' unless found
      protocol.puts(JSON.generate(path: "/c/#{token}", intercepted: true))
    when 'inject_response'
      request = current_request(identity, title) or raise 'fictional request missing'
      mail = Mail.new do
        from 'officer@example.invalid'
        to request.incoming_email
        subject 'Fictional response'
        text_part { body 'Fictional authority response' }
        add_file filename: 'fictional.txt', content: 'Synthetic attachment bytes'
      end
      RequestMailer.receive(mail.encoded, :mailin)
      incoming = request.incoming_messages.order(:id).last or raise 'response missing'
      # Run the real queued masking job synchronously in this offline fixture.
      incoming.get_attachments_for_display.each { |attachment| FoiAttachmentMaskJob.perform_now(attachment) }
      protocol.puts(JSON.generate(incoming_id: incoming.id))
    when 'invalidate_session'
      user = current_user(identity) or raise 'fictional user missing'
      user.update_columns(login_token: SecureRandom.hex(32))
      protocol.puts(JSON.generate(invalidated: true))
    when 'tamper_next_write'
      tamper_next = true
      protocol.puts(JSON.generate(armed: true))
    when 'fail_next_delivery'
      fail_next_delivery = true
      protocol.puts(JSON.generate(armed: true))
    when 'report'
      user = current_user(identity) or raise 'fictional user missing'
      request = current_request(identity, title) or raise 'fictional request missing'
      incoming = request.incoming_messages.order(:id).last
      attachments = incoming ? incoming.get_attachments_for_display : []
      authority_mail = ActionMailer::Base.deliveries.count { |mail| Array(mail.to).include?('records@example.invalid') }
      failed_request = InfoRequest.find_by(title: "#{title} failure")
      report = { confirmed: user.email_confirmed, request_count: InfoRequest.where(user_id: user.id, title: title).count,
                 outgoing_count: request.outgoing_messages.count, incoming_count: request.incoming_messages.count,
                 outgoing_statuses: request.outgoing_messages.order(:id).pluck(:status),
                 failed_request_statuses: failed_request ? failed_request.outgoing_messages.pluck(:status) : [],
                 authority_mail_count: authority_mail, attachment_sha256: attachments.map { |a| Digest::SHA256.hexdigest(a.body) },
                 event_types: request.info_request_events.order(:id).pluck(:event_type),
                 test_mail: ActionMailer::Base.delivery_method == :test, csrf_enabled: ActionController::Base.allow_forgery_protection,
                 csrf_rejections: csrf_rejections,
                 duplicate_request_rejections: duplicate_request_rejections,
                 requests_count: requests.length }
      protocol.puts(JSON.generate(report))
      protocol.flush
      break
    else
      method = input.fetch('method')
      path = input.fetch('path')
      raise 'unsafe method' unless %w[GET POST].include?(method)
      raise 'unsafe route' unless path.start_with?('/profile/', '/new', '/request/', '/c/')
      if authenticator
        raise 'route outside authenticator fixture' unless %w[/profile/sign_in /profile/sign_in/two_factor /profile/sign_out].include?(path)
      end
      requests << { method: method, path: path.split('?').first.sub(%r{\A/c/.*}, '/c/[redacted]') }
      bytes_in = input.fetch('body').pack('C*')
      tampered = tamper_next && method == 'POST'
      if tampered
        pairs = URI.decode_www_form(bytes_in).map { |name, value| [name, name == 'authenticity_token' ? 'invalid-fixture-token' : value] }
        bytes_in = URI.encode_www_form(pairs)
        tamper_next = false
      end
      env = Rack::MockRequest.env_for("https://source.invalid#{path}", method: method,
                                    input: StringIO.new(bytes_in))
      env['HTTP_COOKIE'] = input['cookie'] if input['cookie']
      env['CONTENT_TYPE'] = input['content_type'] if input['content_type']
      env['HTTP_ORIGIN'] = input['origin'] if input['origin']
      env['REMOTE_ADDR'] = ENV.fetch('FYI_REQUESTER_FIXTURE_IP')
      failing_delivery = fail_next_delivery && method == 'POST'
      if failing_delivery
        fail_next_delivery = false
        ActionMailer::Base.delivery_method = :fixture_failure
      end
      begin
        status, headers, response = Rails.application.call(env)
      rescue ActionController::InvalidAuthenticityToken
        status, headers, response = 422, {}, ['']
      ensure
        ActionMailer::Base.delivery_method = :test if failing_delivery
      end
      csrf_rejections += 1 if tampered && [403, 422].include?(status)
      bytes = +''.b
      response.each { |part| bytes << part.b }
      response.close if response.respond_to?(:close)
      if path == '/new' && method == 'POST' && status == 200
        duplicate = Nokogiri::HTML(bytes).at_css('#errorExplanation')
        duplicate_request_rejections += 1 if duplicate && duplicate.text.include?('already created the same request')
      end
      route = if path.start_with?('/c/') then 'confirmation'
              elsif path.start_with?('/profile/sign_up') then 'signup'
              elsif path.start_with?('/profile/sign_in') then 'signin'
              elsif path.start_with?('/profile/sign_out') then 'signout'
              elsif path.start_with?('/new') then 'new_request'
              else 'request' end
      warn "requester fixture route=#{route} status=#{status} cookie=#{!input['cookie'].nil?}"
      if route == 'request' && method == 'POST' && status == 200
        form = Nokogiri::HTML(bytes).at_css('form#preview_form')
        if form
          url = URI.parse(form['action'])
          keys = form.css('input[type="hidden"][name]').map { |field| field['name'] }.sort
          warn "requester fixture followup preview action_suffix=#{url.path.end_with?('/followups')} query_names=#{URI.decode_www_form(url.query.to_s).map(&:first)} hidden=#{keys}"
        end
      end
      if route == 'request' && status.between?(300, 399)
        location = headers['location'] || headers['Location'] || ''
        warn "requester fixture redirect same_host=#{location.include?('source.invalid')} attachment=#{location.include?('/attach/')}"
      end
      selected = {}
      headers.each do |name, value|
        key = name.downcase
        if %w[set-cookie location content-type content-encoding content-length].include?(key)
          selected[key] = key == 'set-cookie' ? Array(value).flat_map { |cookie| cookie.split("\n") } : [value]
        end
      end
      protocol.puts(JSON.generate(status: status, headers: selected, body: bytes.bytes))
    end
    protocol.flush
  end
rescue => error
  warn "requester fixture failed: #{error.class}"
  exit 1
end
