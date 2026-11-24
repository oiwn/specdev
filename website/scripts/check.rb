# Validate generated local URLs, fragments, assets, and static-only output.
require 'cgi'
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
  errors << "#{page}: browser scripts are outside the sketch scope" if html.match?(/<script\b/)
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
puts "Checked #{pages.length} HTML pages: local links, fragments, assets, /specdev/ base, and zero browser scripts."
