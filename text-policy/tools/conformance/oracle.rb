require 'English'
require 'json'
require 'yaml'

kind, directory = ARGV

def source(directory, file)
  File.read(File.join(directory, file))
end

module ActiveModel
  class Validator
  end
  class EachValidator
  end
  module Validations
    class LengthValidator
      def initialize(in:, **)
        @range = binding.local_variable_get(:in)
      end

      def validate_each(record, attribute, value)
        record.errors.add(attribute, :length) unless @range.cover?(value.length)
      end
    end
  end
end

module I18n
  def self.t(key, **) = key
end

class String
  def blank? = match?(/\A[[:space:]]*\z/)
  def present? = !blank?
end

Errors = Struct.new(:messages) do
  def add(_attribute, message, **) = messages.push(message)
end

case kind
when 'x'
  validate = YAML.safe_load_file(File.join(directory, 'validate.yml')).fetch('tests')
  extract = YAML.safe_load_file(File.join(directory, 'extract.yml')).fetch('tests')
  weighted = validate.values_at('WeightedTweetsWithDiscountedEmojiCounterTest', 'UnicodeDirectionalMarkerCounterTest').flatten
  urls = extract.values_at('urls', 'urls_with_indices', 'urls_with_directional_markers', 'tco_urls_with_params').flatten
  puts JSON.generate([weighted, urls])
when 'mastodon'
  require 'uts58'
  class Account
  end
  constants = %w[USERNAME_RE HOST_LABEL_CHAR MENTION_RE]
  account = source(directory, 'account.rb')
  constants.each do |constant|
    Account.class_eval(account.lines.find { |line| line.match?(/^  #{constant}\s*=/) })
  end
  %w[extractor.rb status_length_validator.rb].each { |file| require File.join(directory, file) }
  posting = Class.new do
    def initialize(body, warning, quote)
      @text = body
      @options = { spoiler_text: warning, visibility: :public, sensitive: false }
      @account = Object.new
      def @account.silenced? = false
      @quoted_status = quote ? Object.new : nil
      def @quoted_status.blank? = false if quote
      def @quoted_status.private_visibility? = false if quote
    end

    def fields
      preprocess_attributes!
      [@text, @options[:spoiler_text].to_s]
    end

    def scheduled_in_the_past? = false
  end
  def nil.blank? = true
  method = source(directory, 'post_status_service.rb')[/^  def preprocess_attributes!\n.*?(?=^  def )/m]
  posting.class_eval(method)
  validator = StatusLengthValidator.new
  input = JSON.parse(STDIN.read)
  results = input.map do |body, warning, warning_only, quote|
    body, warning = if warning_only
                      ['', body]
                    else
                      posting.new(body, warning, quote).fields
                    end
    status = Struct.new(:text, :spoiler_text).new(body.strip, warning.strip)
    str = validator.send(:combined_text, status)
    [validator.send(:countable_length, str), !validator.send(:too_long?, status)]
  end
  puts JSON.generate(results)
when 'discourse'
  site = YAML.safe_load_file(File.join(directory, 'site_settings.yml'), aliases: true)
  all_settings = site.values.grep(Hash).reduce({}, :merge)
  site_setting = ->(key) { all_settings.fetch(key).fetch('default') }
  site_module = Module.new
  site_module.define_singleton_method(:method_missing) { |name| site_setting.call(name.to_s) }
  site_module.define_singleton_method(:private_message_title_length) do
    site_setting.call('min_personal_message_title_length')..site_setting.call('max_topic_title_length')
  end
  Object.const_set(:SiteSetting, site_module)
  module DiscoursePluginRegistry
    def self.apply_modifier(_name, value, _record) = value
  end
  %w[stripped_length_validator.rb topic_title_length_validator.rb].each do |file|
    require File.join(directory, file)
  end
  user = Object.new
  def user.try(_method) = false
  title_record = Struct.new(:user, :private_message?, :errors)
  body_record = Struct.new(:errors)
  input = JSON.parse(STDIN.read)
  results = input.map do |preset, text|
    errors = Errors.new([])
    if preset.split('@', 2).first.end_with?('title')
      record = title_record.new(user, preset.include?('-pm-'), errors)
      TopicTitleLengthValidator.new.validate_each(record, :title, text)
    else
      setting = {
        'discourse-first-post@2026-12' => 'min_first_post_length',
        'discourse-reply@2026-12' => 'min_post_length',
        'discourse-pm-body@2026-12' => 'min_personal_message_post_length',
      }.fetch(preset)
      StrippedLengthValidator.validate(
        body_record.new(errors), :raw, text,
        site_setting.call(setting)..site_setting.call('max_post_length'),
        strip_uploads: site_setting.call('prevent_uploads_only_posts'),
      )
    end
    errors.messages.empty?
  end
  puts JSON.generate(results)
end
