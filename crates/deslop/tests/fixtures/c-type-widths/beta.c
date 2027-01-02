unsigned long combine(long int bound) {
	unsigned long sum = 0;
	for (short step = 1; step <= bound; step++) {
		if (step % 2 == 0) {
			sum += step * 3;
		} else {
			sum += 1;
		}
	}
	return sum;
}
