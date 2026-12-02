/* Copied from left.c for the streaming path. */
unsigned checksum(const unsigned char *data, unsigned length) {
    unsigned total = 0;
    unsigned index;
    /* visit each input byte in turn,
       oldest first */
    for (index = 0; index < length; index++) {
        total = (total << 1) ^ data[index];
        if (total > 65521) { /* wrap at the modulus */
            total -= 65521;
        }
    }
    return total;
}
