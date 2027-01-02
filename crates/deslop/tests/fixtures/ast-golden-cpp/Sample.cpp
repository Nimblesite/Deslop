// Sample exercises the C++ normalisation rules on the tables C shares:
// identifier collapse (namespace, auto, type and field names), literal
// collapse (raw string content and delimiter, user-defined literal suffix,
// nullptr), comment drop, and the structural forms most likely to shift
// between tree-sitter-cpp revisions: modules, concepts, templates, member
// declarations, operator overloads, lambdas, structured bindings, range-for,
// `if constexpr` / `if consteval`, explicit object parameters, coroutines,
// fold expressions and exception handling.
#include <vector>
#include "widget.hpp"
#define SQUARE(x) ((x) * (x))
import std;
export module shapes;

namespace acme::geo {

template <typename T>
concept Numeric = std::integral<T> || std::floating_point<T>;

template <Numeric T, std::size_t N = 3>
class Vec : public Base, private Mixin<T> {
public:
    Vec() = default;
    explicit Vec(T v) : x_(v), y_{v} {}
    virtual ~Vec() noexcept override;
    Vec(const Vec&) = delete;
    Vec& operator=(Vec&& other) noexcept { x_ = std::move(other.x_); return *this; }
    bool operator==(const Vec& o) const { return x_ == o.x_ && y_ != o.y_; }
    auto operator<=>(const Vec&) const = default;
    [[nodiscard]] constexpr T dot(const Vec& o) const noexcept { return x_ * o.x_ + y_ * o.y_; }
    virtual void draw() const = 0;
    static inline int count = 0;
    void self(this Vec& me, int k);
private:
    T x_{}, y_{};
    friend class Other;
};

template <typename T> T Vec<T>::length() const { return x_; }

auto compute(std::vector<int>& xs) -> int {
    int total = 0;
    for (auto& x : xs) { total += x; }
    for (int i = 0; i < 10; ++i) { total -= i; total <<= 1; }
    auto f = [&total, k = 2](int a) mutable -> int { return a * k + total; };
    auto [a, b] = std::pair{1, 2};
    if (auto it = xs.begin(); it != xs.end()) { total = *it; }
    if constexpr (sizeof(int) == 4) { total = ~total; }
    if consteval { total = 1; }
    int* p = new int[5]; delete[] p; p = nullptr;
    auto s = R"raw(hello "x" \n)raw"; auto w = L"wide"; auto u = u8"utf";
    auto lit = 10ms + 5_km; char c = 'a';
    try { throw std::runtime_error("bad"); } catch (const std::exception& e) { return -1; } catch (...) { }
    Foo* q = static_cast<Foo*>(ptr); auto d = dynamic_cast<Bar&>(*q);
    using Alias = std::map<std::string, std::vector<int>>;
    typedef unsigned long ulong_t;
    switch (total) { case 1: break; default: [[fallthrough]]; }
    co_await task(); co_yield 5; co_return total;
    return requires(T t) { t.foo(); } ? a->b : c.d;
}

enum class Color : unsigned char { Red, Green = 2 };
struct Point { int x; int y; };
extern "C" { void c_api(int); }
int free_fn(int a, int b);
template <typename... Ts> void variadic(Ts&&... args) { (print(args), ...); }
int by_value(int n) { auto f = [=](int a) { return a + n; }; return f(1); }
int by_reference(int n) { auto g = [&](int a) { return a + n; }; return g(1); }
static_assert(sizeof(int) == 4, "int");
}  // namespace acme::geo
