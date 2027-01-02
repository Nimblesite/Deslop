#ifndef LEGACY_H
#define LEGACY_H

struct node {
	int value;
	struct node *next;
};

static inline int chain_length(const struct node *head) {
	int length = 0;
	for (const struct node *cursor = head; cursor != 0; cursor = cursor->next) {
		length += 1;
	}
	return length;
}

#endif
