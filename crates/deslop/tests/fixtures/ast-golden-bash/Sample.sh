#!/usr/bin/env bash
# Sample exercises the Bash normalisation rules: variable-name collapse,
# word / number / string-content / heredoc-body collapse, comment and
# shebang drop, the named test operators (-z, -f, =~) kept by spelling, and
# the behaviour-bearing tokens the grammar leaves unfielded: && and ||,
# | and |&, > and >>, while and until, for and select, = and +=, and the
# declaration keywords.
set -euo pipefail
source ./lib.sh
readonly VERSION="1.2.3"
declare -a files=(one two "three four")
declare -A map=([a]=1 [b]=2)
export PATH="$HOME/bin:$PATH"

log() { echo "[$(date +%T)] $*" >&2; }

function deploy {
    local env=$1 tag=${2:-latest}
    if [[ -z "$env" || "$env" != prod* ]]; then log "bad env"; return 1; fi
    if [ "$tag" = "latest" ] && [ -f Dockerfile ]; then docker build -t "app:$tag" . ; elif test -d k8s; then :; else exit 2; fi
    for f in "${files[@]}"; do cp "$f" "/tmp/${f%.txt}.bak" || rm -f "$f"; done
    for ((i = 0; i < 10; i++)); do total=$((total + i * 2)); done
    while read -r line; do echo "$line" | grep -q foo && count=$((count+1)); done < input.txt
    case "$env" in
        prod|staging) kubectl apply -f k8s/ ;;
        dev*) echo dev ;;
        *) echo unknown; exit 1 ;;
    esac
    cat <<EOF2 > out.txt
hello $env $(whoami)
EOF2
    cat <<-'RAW' | tr a-z A-Z
	raw $text
	RAW
    diff <(sort a) <(sort b) > /dev/null 2>&1 &
    curl -s "https://x/$tag" | jq -r '.items[] | .name' | sort -u | head -5 > names 2>> err.log
    [[ $line =~ ^[0-9]+$ ]] && echo num
    arr+=("x"); unset arr[0]; echo "${#arr[@]} ${arr[*]:1:2} ${var^^} ${var//a/b} $? $# $$ $!"
    result=`legacy cmd`; x=$'ansi\n'; y=$"translated"
    { echo a; echo b; } | wc -l; ( cd /tmp && ls )
    until false; do break; done; select opt in a b; do echo "$opt"; done
    trap 'rm -f "$tmp"' EXIT
    ! grep -q x file
    cmd1 && cmd2 || cmd3; cmd4 ; cmd5 |& tee log
    VAR=1 OTHER=2 make build
    here <<< "string"
    case "$env" in a) one ;& b) two ;;& c) three ;; esac
    tee >(gzip > log.gz) < input
}
deploy "$@"
