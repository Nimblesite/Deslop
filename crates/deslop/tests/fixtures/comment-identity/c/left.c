/* Sums the bytes of a buffer into a rolling checksum. */
unsigned checksum(const unsigned char *data, unsigned length) {
    unsigned total = 0;
    unsigned index;
    /* walk every byte */
    for (index = 0; index < length; index++) {
        total = (total << 1) ^ data[index]; // fold the byte in
        if (total > 65521) {
            total -= 65521;
        }
    }
    return total;
}
