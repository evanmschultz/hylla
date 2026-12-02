# Declaration constructs a Ruby file can carry.
require "json"

module Greeting
  VERSION = "1.0"

  class Speaker
    attr_reader :name

    def initialize(name)
      @name = name
    end

    def speak
      "hello #{name}"
    end

    def self.build(name)
      new(name)
    end

    class << self
      def default
        build("world")
      end
    end
  end
end

def free
  Greeting::Speaker.default.speak
end

puts free
