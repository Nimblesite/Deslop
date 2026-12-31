#pragma once
#include <string>

namespace layout {

class Panel : public Container {
public:
	int extent(const std::string& title) const {
		int span = 0;
		for (const auto& letter : title) {
			if (letter == ' ') {
				span += 4;
			} else {
				span += 9;
			}
		}
		return span;
	}
};

}  // namespace layout
