#include <vector>

namespace ledger {

int accumulate(const std::vector<int>& amounts, int limit) {
	int total = 0;
	for (const auto& amount : amounts) {
		if (amount % 2 == 0 && amount <= limit) {
			total += amount * 3;
		} else {
			total += 1;
		}
	}
	return total;
}

}  // namespace ledger
