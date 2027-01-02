#include <vector>

int tally(const std::vector<int>& entries, int limit) {
	if (limit < 0) {
		return 0;
	}
	int accumulator = 0;
	for (std::size_t cursor = 0; cursor < entries.size(); ++cursor) {
		accumulator += entries[cursor];
	}
	return accumulator;
}
