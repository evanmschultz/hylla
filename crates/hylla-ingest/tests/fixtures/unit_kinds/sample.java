// Declaration constructs a Java compilation unit can carry.
package sample.shapes;

import java.util.ArrayList;
import java.util.List;

public class Shapes {

    public enum Color {
        RED,
        GREEN,
        BLUE
    }

    public interface Shape {
        String name();

        double area();
    }

    public record Named(String value) {}

    @FunctionalInterface
    public interface AreaFunc {
        double apply(double side);
    }

    public static final int MAX = 16;

    private final List<Shape> shapes = new ArrayList<>();

    public Shapes() {
        this.shapes.add(new Square("s", 2.0));
    }

    public abstract static class Base implements Shape {
        private final String name;

        protected Base(String name) {
            this.name = name;
        }

        @Override
        public String name() {
            return this.name;
        }

        @Override
        public abstract double area();
    }

    public static final class Square extends Base {
        private final double side;

        Square(String name, double side) {
            super(name);
            this.side = side;
        }

        @Override
        public double area() {
            return this.side * this.side;
        }
    }

    public double total() {
        double sum = 0;
        for (Shape shape : this.shapes) {
            sum += shape.area();
        }
        return sum;
    }

    public static <T extends Comparable<T>> T max(T a, T b) {
        return a.compareTo(b) >= 0 ? a : b;
    }
}
