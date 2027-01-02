#include <map>
#include <string>

int tally(const std::map<std::string, int>& counts) {
	int total = 0;
	for (const auto& [name, count] : counts) {
		total += count;
	}
	return total;
}
