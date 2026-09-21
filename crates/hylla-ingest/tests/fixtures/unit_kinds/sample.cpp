// Declaration constructs a C++ translation unit can carry.
#include <memory>
#include <string>
#include <vector>

namespace sample {

constexpr int kMax = 16;

enum class Color { Red, Green, Blue };

struct Point {
  int x = 0;
  int y = 0;
};

class Shape {
 public:
  explicit Shape(std::string name) : name_(std::move(name)) {}
  virtual ~Shape() = default;
  virtual double area() const = 0;
  const std::string& name() const { return name_; }

 private:
  std::string name_;
};

class Square final : public Shape {
 public:
  Square(std::string name, double side) : Shape(std::move(name)), side_(side) {}
  double area() const override { return side_ * side_; }

 private:
  double side_ = 0.0;
};

template <typename T>
T twice(T value) {
  return value + value;
}

using Shapes = std::vector<std::unique_ptr<Shape>>;

int total(const Shapes& shapes) {
  int sum = 0;
  for (const auto& shape : shapes) {
    sum += static_cast<int>(shape->area());
  }
  return sum;
}

}  // namespace sample

int main() {
  sample::Shapes shapes;
  shapes.push_back(std::make_unique<sample::Square>("s", 2.0));
  return sample::total(shapes) + sample::twice(1);
}
