#!/usr/bin/env bash

prune_branches() {
	git fetch --prune origin
	git branch --merged main | grep -v 'main' | while read -r branch; do
		git branch -d "$branch"
	done
	git gc --quiet
}
