using Fixture.Geo;

namespace Fixture.App;

public static class Report
{
    public static string Describe(int side)
    {
        return "area=" + Geometry.SquareArea(side);
    }
}
