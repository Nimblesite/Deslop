#pragma once

namespace geometry {

class Shape {
public:
	Shape();
	virtual ~Shape();
	virtual double area() const = 0;
	virtual double perimeter() const = 0;
	double scale(double factor);
	bool contains(double x, double y) const;
	void rotate(double degrees);
	void translate(double dx, double dy);
};

}  // namespace geometry
