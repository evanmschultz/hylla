# Declaration constructs a Ruby file can carry.
require 'set'

module Sample
  MAX = 16

  class Error < StandardError; end

  module Describable
    def describe
      "#{self.class.name}: #{name}"
    end
  end

  class Shape
    include Describable

    attr_reader :name

    def initialize(name)
      @name = name
    end

    def area
      raise NotImplementedError, 'subclass owes area'
    end

    def self.build(name)
      new(name)
    end

    class << self
      def kind
        :shape
      end
    end
  end

  class Square < Shape
    def initialize(name, side)
      super(name)
      @side = side
    end

    def area
      @side * @side
    end
  end

  def self.total(shapes)
    shapes.reduce(0) { |sum, shape| sum + shape.area }
  end
end
