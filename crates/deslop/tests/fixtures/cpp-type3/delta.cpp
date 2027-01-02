#include <vector>

int aggregate(const std::vector<int>& samples, int bound) {
	if (bound < 0) {
		return 0;
	}
	int running = 0;
	for (std::size_t step = 0; step < samples.size(); ++step) {
		running += samples[step];
		running += 2;
	}
	return running;
}
