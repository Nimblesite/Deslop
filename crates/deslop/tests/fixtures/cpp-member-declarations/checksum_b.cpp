#include "socket.hpp"

unsigned int mix_digest(const unsigned char* payload, unsigned int size) {
	unsigned int seed = 17;
	for (unsigned int index = 0; index < size; ++index) {
		seed = seed * 31 + payload[index];
		if (seed % 7 == 0) {
			seed ^= index;
		}
	}
	return seed;
}
