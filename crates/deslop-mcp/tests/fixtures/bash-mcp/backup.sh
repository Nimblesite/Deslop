#!/usr/bin/env bash
set -euo pipefail

ship_archives() {
	local staging=$1
	local target=$2
	local count=0
	for archive in "$staging"/*.tar.gz; do
		if [[ -f "$archive" && -s "$archive" ]]; then
			aws s3 cp "$archive" "s3://$target/releases/" --only-show-errors
			count=$((count + 1))
		else
			echo "skipping $archive" >&2
		fi
	done
	echo "uploaded $count artifacts"
}

ship_archives "$@"
