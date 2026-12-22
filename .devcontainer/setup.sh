#!/usr/bin/env bash
# [CI-LINUX-CLOUD] Installs everything Deslop needs and runs no check. The dev
# container, Claude Code cloud (CLOUD-SETUP.md and .claude/settings.json),
# Google Antigravity Remote Agents (.agents/environment.json), and Codex Cloud
# all run it, so it is safe to run again.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

session_path="$PATH"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$HOME/.elan/bin:$PATH"
bash scripts/ci/install-tools.sh toolchains
make setup

# A cloud session may not inherit this script's PATH, so link tools onto /usr/local/bin.
for tool in rustup cargo rustc rustfmt cargo-fmt cargo-clippy clippy-driver cargo-llvm-cov cargo-kani kani elan lake lean typediagram; do
  target="$(command -v "$tool")"
  [ "$(PATH="$session_path" command -v "$tool" 2>/dev/null || true)" = "$target" ] && continue
  link=(ln -sf "$target" "/usr/local/bin/$tool")
  if [ "$(id -u)" = 0 ]; then "${link[@]}"; else sudo "${link[@]}"; fi
done
