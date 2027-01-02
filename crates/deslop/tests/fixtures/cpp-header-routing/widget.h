#pragma once
#include <string>

namespace ui {

class Widget : public Element {
public:
	int measure(const std::string& label) const {
		int width = 0;
		for (const auto& glyph : label) {
			if (glyph == ' ') {
				width += 4;
			} else {
				width += 9;
			}
		}
		return width;
	}
};

}  // namespace ui
