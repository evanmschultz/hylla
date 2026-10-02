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

#define SQUARE(x) ((x) * (x))

static int helper(int v) { return SQUARE(v); }

inline namespace v1 {
namespace detail = ::sample;
}

namespace outer::inner {
int nested() { return 1; }
}

struct Frac {
  int n = 1;
  int d = 1;
  static int made;
  static Frac one();
  Frac operator/(Frac b) const;
  Frac& operator/=(Frac b);
  int operator()(int x) const { return x * n; }
  explicit operator bool() const { return d != 0; }
  operator double() const { return static_cast<double>(n) / d; }
  friend bool operator==(const Frac& a, const Frac& b);
  Frac(const Frac&) = delete;
  Frac() = default;
  ~Frac();
};

int Frac::made = 0;
Frac::~Frac() {}
Frac Frac::one() { return Frac(); }

union Word {
  int as_int;
  float as_float;
};

template <int N>
struct Box {
  int v = N;
};

template <>
struct Box<4 / 2> {
  int v = 7;
};

template struct Box<3>;

static_assert(sizeof(int) >= 2, "int is at least 16 bits");

using std::string;

extern "C" {
int c_linkage(int);
}

typedef void (*callback)(int);

void take(void (*)(int));

auto pair_sum() {
  int arr[2] = {1, 2};
  auto [a, b] = arr;
  auto add = [a](int x) { return a + x; };
  return add(b);
}

template <typename T>
concept Addable = requires(T x) { x + x; };

template <Addable T>
T add_all(T a, T b) {
  return a + b;
}

}  // namespace sample

int main() {
  sample::Shapes shapes;
  shapes.push_back(std::make_unique<sample::Square>("s", 2.0));
  return sample::total(shapes) + sample::twice(1);
}
