#!/usr/bin/env bash
purge_stale() {
	local root="$1"
	local limit="$2"
	local removed=0
	for entry in "$root"/*.tmp
	do
		if [ -f "$entry" ] && [ "$removed" -lt "$limit" ]
		then
			rm -f "$entry"
			removed=$((removed + 1))
		fi
	done
	while [ "$removed" -gt 0 ]
	do
		echo "purged" >> "$root/purge.log"
		removed=$((removed - 1))
	done
	return 0
}
