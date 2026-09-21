// Declaration constructs a C# compilation unit can carry.
using System;
using System.Collections.Generic;

namespace Sample.Shapes
{
    public enum Color
    {
        Red,
        Green,
        Blue
    }

    public delegate double AreaFunc(double side);

    public interface IShape
    {
        string Name { get; }
        double Area();
    }

    public struct Point
    {
        public int X;
        public int Y;

        public Point(int x, int y)
        {
            X = x;
            Y = y;
        }
    }

    public record Named(string Value);

    public abstract class Shape : IShape
    {
        private readonly string _name;

        protected Shape(string name)
        {
            _name = name;
        }

        public string Name => _name;

        public abstract double Area();

        public event EventHandler? Resized;

        protected void RaiseResized() => Resized?.Invoke(this, EventArgs.Empty);
    }

    public sealed class Square : Shape
    {
        private const double Scale = 1.0;
        private double _side;

        public Square(string name, double side) : base(name)
        {
            _side = side;
        }

        public double Side
        {
            get => _side;
            set
            {
                _side = value;
                RaiseResized();
            }
        }

        public override double Area() => _side * _side * Scale;
    }

    public static class Totals
    {
        public static double Sum(IEnumerable<IShape> shapes)
        {
            double total = 0;
            foreach (var shape in shapes)
            {
                total += shape.Area();
            }

            return total;
        }
    }
}
