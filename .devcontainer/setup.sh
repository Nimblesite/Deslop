#!/usr/bin/env bash
# [CI-LINUX-CLOUD] Installs everything Deslop needs and runs no check. The dev
# container, the Claude cloud environment (CLOUD-SETUP.md) and the SessionStart
# hook in .claude/settings.json all run it, so it is safe to run again.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

session_path="$PATH"
export PATH="$PATH:${CARGO_HOME:-$HOME/.cargo}/bin:$HOME/.elan/bin"
bash scripts/ci/install-tools.sh toolchains
make setup

# A session does not see this script's PATH, so link what it could not find.
for tool in rustup cargo rustc rustfmt cargo-fmt cargo-clippy clippy-driver cargo-llvm-cov cargo-kani kani elan lake lean typediagram; do
  PATH="$session_path" command -v "$tool" >/dev/null && continue
  link=(ln -sf "$(command -v "$tool")" "/usr/local/bin/$tool")
  if [ "$(id -u)" = 0 ]; then "${link[@]}"; else sudo "${link[@]}"; fi
done
