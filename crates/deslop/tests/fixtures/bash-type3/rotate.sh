#!/usr/bin/env bash

rotate_logs() {
	local log_dir=$1
	local kept=0
	for entry in "$log_dir"/*.log; do
		if [[ -f "$entry" ]]; then
			gzip -9 "$entry"
			mv "$entry.gz" "$log_dir/archive/"
			kept=$((kept + 1))
		fi
	done
	echo "rotated $kept logs"
}
