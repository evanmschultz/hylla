package app;

import geo.Geometry;

public final class Report {
    public static String report(int side) {
        return "area=" + Geometry.squareArea(side);
    }
}
