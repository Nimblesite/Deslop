#include "shape.hpp"

unsigned int fold_checksum(const unsigned char* bytes, unsigned int length) {
	unsigned int state = 17;
	for (unsigned int offset = 0; offset < length; ++offset) {
		state = state * 31 + bytes[offset];
		if (state % 7 == 0) {
			state ^= offset;
		}
	}
	return state;
}
