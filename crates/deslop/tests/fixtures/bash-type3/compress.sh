#!/usr/bin/env bash

compress_reports() {
	local report_dir=$1
	local done_count=0
	for report in "$report_dir"/*.log; do
		if [[ -f "$report" ]]; then
			gzip -9 "$report"
			mv "$report.gz" "$report_dir/archive/"
			chmod 0440 "$report_dir/archive/$(basename "$report").gz"
			done_count=$((done_count + 1))
		fi
	done
	echo "rotated $done_count logs"
}
