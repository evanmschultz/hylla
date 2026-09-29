require_relative "geometry"

module Report
  def self.report(side)
    "area=#{Geometry.square_area(side)}"
  end
end
