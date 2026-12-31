#include <vector>

namespace billing {

int summarise(const std::vector<int>& readings, int ceiling) {
	int running = 0;
	for (const auto& reading : readings) {
		if (reading % 2 == 0 && reading <= ceiling) {
			running += reading * 3;
		} else {
			running += 1;
		}
	}
	return running;
}

}  // namespace billing
