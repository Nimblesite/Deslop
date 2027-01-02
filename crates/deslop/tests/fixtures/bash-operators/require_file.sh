#!/usr/bin/env bash

require_inputs() {
	local manifest=$1
	local attempts=$2
	while [[ $attempts -gt 0 ]]; do
		if [[ -f "$manifest" ]] && grep -q version "$manifest"; then
			cat "$manifest" > /tmp/inputs.lock
			return 0
		fi
		attempts=$((attempts - 1))
	done
	return 1
}
