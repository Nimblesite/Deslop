#!/usr/bin/env bash
set -euo pipefail

publish_artifacts() {
	local source_dir=$1
	local bucket=$2
	local uploaded=0
	for artifact in "$source_dir"/*.tar.gz; do
		if [[ -f "$artifact" && -s "$artifact" ]]; then
			aws s3 cp "$artifact" "s3://$bucket/releases/" --only-show-errors
			uploaded=$((uploaded + 1))
		else
			echo "skipping $artifact" >&2
		fi
	done
	echo "uploaded $uploaded artifacts"
}

publish_artifacts "$@"
