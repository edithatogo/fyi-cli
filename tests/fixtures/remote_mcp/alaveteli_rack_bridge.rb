# Test-only JSON-lines bridge to the actual pinned Rails application's Rack entrypoint.
# The caller must run this process inside the documented network-denying sandbox.
require 'json'
require 'stringio'
require 'digest'

protocol = STDOUT.dup
$stdout = STDERR
require File.join(Dir.pwd, 'config/environment')
require 'rack/mock'

raise 'test environment required' unless Rails.env.test?
raise 'test mail delivery required' unless ActionMailer::Base.delivery_method == :test
db_config = ActiveRecord::Base.connection_db_config.configuration_hash
socket_dir = ENV.fetch('FYI_MCP_STOCK_PG_SOCKET')
raise 'isolated PostgreSQL socket required' unless socket_dir.start_with?('/') && db_config[:host] == socket_dir
raise 'isolated database required' unless db_config[:database] == 'alaveteli_stock_fixture' &&
                                         ENV.fetch('FYI_MCP_STOCK_DATABASE') == 'alaveteli_stock_fixture' &&
                                         db_config[:username] == 'fixture'

body = PublicBody.find_or_create_by!(api_key: '<injected-at-runtime>') do |record|
  record.name = 'Fictional Records Office'
  record.short_name = 'Fictional Office'
  record.request_email = 'records@example.invalid'
  record.last_edit_editor = 'fixture'
  record.last_edit_comment = 'fixture'
end
initial_id = InfoRequest.maximum(:id).to_i
ActionMailer::Base.deliveries.clear
requests = []

class FixtureIsolationMailer < ActionMailer::Base
  def probe
    mail(from: 'sender@example.invalid', to: 'recipient@example.invalid',
         subject: 'Fictional isolation probe', body: 'Fictional message')
  end
end

STDIN.each_line do |line|
  input = JSON.parse(line)
  if input['command'] == 'report'
    created = InfoRequest.where(public_body_id: body.id).where('id > ?', initial_id)
    request = created.order(:id).last
    actual_deliveries = ActionMailer::Base.deliveries.length
    FixtureIsolationMailer.probe.deliver_now
    incoming = request ? request.incoming_messages.order(:id).to_a : []
    report = {
      rails_environment: Rails.env, mail_delivery_method: ActionMailer::Base.delivery_method,
      mail_deliveries_during_import: actual_deliveries,
      mail_probe_intercepted: ActionMailer::Base.deliveries.length == actual_deliveries + 1,
      request_count: created.count,
      request_id: request&.id, title: request&.title, status: request&.calculate_status,
      requests: requests,
      outgoing_bodies: request ? request.outgoing_messages.order(:id).map(&:body) : [],
      incoming_bodies: incoming.map(&:get_main_body_text_folded),
      events: request ? request.info_request_events.order(:id).pluck(:event_type) : [],
      attachments: incoming.flat_map do |message|
        message.get_attachments_for_display.map do |attachment|
          { filename: attachment.filename, sha256: Digest::SHA256.hexdigest(attachment.body) }
        end
      end
    }
    protocol.puts(JSON.generate(report))
    protocol.flush
    break
  end

  raise 'unsupported method' unless %w[GET POST].include?(input.fetch('method'))
  path = input.fetch('path')
  raise 'unexpected route' unless path.start_with?('/api/v2/request')
  requests << { method: input.fetch('method'), path: path.split('?').first }
  env = Rack::MockRequest.env_for(
    "https://source.invalid#{path}", method: input.fetch('method'),
    input: StringIO.new(input.fetch('body').pack('C*'))
  )
  env['CONTENT_TYPE'] = input['content_type'] if input['content_type']
  env['HTTP_IF_MATCH'] = input['if_match'] if input['if_match']
  status, headers, response = Rails.application.call(env)
  bytes = +''.b
  response.each { |part| bytes << part.b }
  response.close if response.respond_to?(:close)
  begin
    parsed = JSON.parse(bytes)
    warn "fixture response status=#{status} fields=#{parsed.respond_to?(:keys) ? parsed.keys.sort : []}"
  rescue JSON::ParserError
    warn "fixture response status=#{status} non-JSON body"
  end
  evidence_headers = headers.each_with_object({}) do |(name, value), selected|
    key = name.downcase
    selected[key] = value if %w[content-type content-length content-encoding etag].include?(key)
  end
  protocol.puts(JSON.generate(status: status, body: bytes.bytes, etag: headers['etag'],
                              headers: evidence_headers))
  protocol.flush
end
