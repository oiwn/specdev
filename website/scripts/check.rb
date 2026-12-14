# Validate generated local URLs, fragments, assets, and script sources.
require 'cgi'
require 'json'
require 'uri'

root = File.expand_path('../public', __dir__)
base = '/specdev/'
errors = []
pages = Dir.glob(File.join(root, '**/*.html'))
guides = %w[getting-started commands configuration server]
guides.each do |name|
  source = File.read(File.expand_path("../../docs/#{name}.md", __dir__))
  staged = File.read(File.expand_path("../content/docs/#{name}.md", __dir__))
  errors << "#{name}: staged content differs from source" unless staged.split("+++\n", 3).last == "\n" + source
end
staged_names = Dir.glob(File.expand_path('../content/docs/*.md', __dir__)).map { |path| File.basename(path, '.md') }
errors << 'Unexpected stale staged guide' unless staged_names.sort == (guides + ['_index']).sort
pages.each do |page|
  html = File.read(page)
  openings = html.scan(/<script(?=[\s\/>])/i)
  scripts = html.scan(%r{<script(?=[\s\/>])((?:"[^"]*"|'[^']*'|[^'">])*)>(.*?)</script\s*>}im)
  errors << "#{page}: malformed script tag" if openings.length != scripts.length
  scripts.each do |attributes, body|
    sources = attributes.scan(/\s+([^\s=\/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/)
                        .select { |name, *| name.casecmp?('src') }
                        .map { |_, *values| values.compact.first.to_s }
    source = CGI.unescapeHTML(sources.first.to_s)
    path = source.delete_prefix('https://oiwn.github.io')
    allowed = path.match?(%r{\A/specdev/js/(?:[\w-]+/)*[\w.-]+\.js\z})
    unless sources.length == 1 && body.strip.empty? && allowed && File.file?(File.join(root, path.delete_prefix(base)))
      errors << "#{page}: scripts must load a local /specdev/js/ asset and have no inline code"
    end
  end
  html.scan(/\sdata-demo\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/i).each do |values|
    raw = values.compact.first
    url = URI.parse(CGI.unescapeHTML(raw))
    path = url.path.to_s
    if (url.host && url.host != 'oiwn.github.io') ||
       (url.scheme && !%w[http https].include?(url.scheme)) ||
       (path.start_with?('/') && !path.start_with?(base))
      errors << "#{page}: demo URL must be local: #{raw}"
      next
    end
    target = if path.start_with?(base)
               File.expand_path(path.delete_prefix(base), root)
             else
               File.expand_path(path, File.dirname(page))
             end
    unless target.start_with?(root + '/') && File.file?(target)
      errors << "#{page}: missing demo file: #{raw}"
      next
    end
    demo = JSON.parse(File.read(target))
    sequence = demo.is_a?(Hash) && demo['type'] == 'crew' ? 'events' : 'frames'
    unless demo.is_a?(Hash) && demo[sequence].is_a?(Array) && !demo[sequence].empty?
      errors << "#{page}: demo JSON requires a nonempty #{sequence} array: #{raw}"
      next
    end
    if sequence == 'events' && demo[sequence].any? { |event|
      !event.is_a?(Hash) || !event['caption'].is_a?(String) ||
        !event['hold_ms'].is_a?(Integer) || event['hold_ms'] <= 0
    }
      errors << "#{page}: crew demo events require a caption and positive hold_ms: #{raw}"
    end
  rescue URI::InvalidURIError, JSON::ParserError => error
    errors << "#{page}: invalid demo #{raw}: #{error.message}"
  end
  html.scan(/\b(?:href|src)="([^"]+)"/).flatten.each do |raw|
    url = URI.parse(CGI.unescapeHTML(raw))
    next if url.scheme && !%w[http https].include?(url.scheme)
    next if url.host && url.host != 'oiwn.github.io'
    path = url.path
    if path.start_with?('/')
      unless path.start_with?(base)
        errors << "#{page}: URL escapes project base: #{raw}"
        next
      end
      target = File.join(root, path.delete_prefix(base))
    else
      target = path.empty? ? page : File.expand_path(path, File.dirname(page))
    end
    target = File.join(target, 'index.html') if File.directory?(target)
    unless File.file?(target) && target.start_with?(root + '/')
      errors << "#{page}: missing local target: #{raw}"
      next
    end
    if url.fragment && !url.fragment.empty?
      ids = File.read(target).scan(/\bid="([^"]+)"/).flatten
      errors << "#{page}: missing fragment: #{raw}" unless ids.include?(CGI.unescape(url.fragment))
    end
  rescue URI::InvalidURIError => error
    errors << "#{page}: invalid URL #{raw}: #{error.message}"
  end
end
abort errors.join("\n") unless errors.empty?
puts "Checked #{pages.length} HTML pages: local links, fragments, assets, /specdev/ base, local script sources, and demo JSON."
