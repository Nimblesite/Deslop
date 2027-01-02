#!/usr/bin/env bash

check_health() {
	local url=$1
	local status
	status=$(curl -s -o /dev/null -w '%{http_code}' "$url")
	case "$status" in
		200) echo "healthy" ;;
		503) echo "degraded" ;;
		*) echo "down"; return 1 ;;
	esac
}
