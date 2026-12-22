#!/usr/bin/env bash
## [CI-LINUX-TOOLS] Installs the tools Deslop's checks need. The CI workflows,
## the dev container and `make setup` all run this script, and every version
## below is written here and nowhere else.
##
## Usage: scripts/ci/install-tools.sh <set>...
##   typediagram  wire-model generator, needed by every cargo build
##   llvm-cov     cargo-llvm-cov, collects and reports Rust coverage
##   kani         Kani verifier and its toolchain
##   lean         elan and the Lean release proofs/lean-toolchain names
##   headless     display and session bus for headless VS Code (Linux)
##   runner       packages a hosted Ubuntu runner already has (Linux)
##   all          every set this machine supports
##
## A tool already present at the pinned version is left alone.

set -euo pipefail

TYPEDIAGRAM_VERSION=0.11.0
LLVM_COV_VERSION=0.9.4
KANI_VERSION=0.68.0
ELAN_VERSION=4.5.0
HEADLESS_PACKAGES=(xvfb dbus dbus-x11)
# The two libraries bring in everything VS Code links that a runner has through Chrome.
RUNNER_PACKAGES=(build-essential git-lfs jq libasound2t64 libgtk-3-0t64 time unzip zip)
APT_ATTEMPTS=3
APT_TIMEOUT_SECONDS=150

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CARGO_BIN="${CARGO_HOME:-$HOME/.cargo}/bin"

die() { echo "install-tools: $*" >&2; exit 1; }

is_linux() { [ "$(uname -s)" = Linux ]; }

host_triple() {
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) echo x86_64-unknown-linux-gnu ;;
    Linux-aarch64) echo aarch64-unknown-linux-gnu ;;
    Darwin-x86_64) echo x86_64-apple-darwin ;;
    Darwin-arm64) echo aarch64-apple-darwin ;;
    MINGW*-x86_64 | MSYS*-x86_64) echo x86_64-pc-windows-msvc ;;
    *) die "unsupported host $(uname -sm)" ;;
  esac
}

# The SHA-256 GitHub publishes for each release archive.
archive_sha256() {
  case "$1" in
    cargo-llvm-cov-x86_64-unknown-linux-gnu) echo d01fe75620737e7319bedcee93cd3a44d312ed0c0702cff6d4ea3e1a1f98b482 ;;
    cargo-llvm-cov-aarch64-unknown-linux-gnu) echo ec696360f94e7fca7ab941f4ac234edb5e6172c3132eff7fd6458b240f8d22b9 ;;
    cargo-llvm-cov-x86_64-apple-darwin) echo 00bd9128d1212c7643f7a9251313999f38d4ffa0dc1de309b8a83e92b7c54683 ;;
    cargo-llvm-cov-aarch64-apple-darwin) echo 9e913b05b0c9760dd1149be824af3f57aa2f5123d546f6a15f200bd24f48ae21 ;;
    cargo-llvm-cov-x86_64-pc-windows-msvc) echo 143edde62449357235268790a7a30577636d977100e37e5177b91ded2c84389f ;;
    elan-x86_64-unknown-linux-gnu) echo 797beeb1244d07a6887942f85b32b5c03339c5a69adbb24ffa6ca747eb6bd5e4 ;;
    elan-aarch64-unknown-linux-gnu) echo bcbd317af7c5b6a14c55cbaa601045f4bd2513ec36ae38cc0764bd894e270695 ;;
    elan-x86_64-apple-darwin) echo bc2d0b6e303237480fe03080469f758748775a3f84d84c979e6ecce0517f425e ;;
    elan-aarch64-apple-darwin) echo 168e74a381e01c4d6d322f04dc72ab08fec416cbfb3aaa7805f209231f61acf6 ;;
    *) die "no pinned checksum for $1" ;;
  esac
}

# Unpacks a release archive into a directory, only after its checksum matches.
fetch_release() {
  local repo="$1" tag="$2" name="$3" into="$4" expected actual
  expected="$(archive_sha256 "$name")"
  curl -fsSL --retry 3 -o "$into/archive.tar.gz" "https://github.com/$repo/releases/download/$tag/$name.tar.gz"
  if command -v sha256sum >/dev/null; then
    actual="$(sha256sum < "$into/archive.tar.gz")"
  else
    actual="$(shasum -a 256 < "$into/archive.tar.gz")"
  fi
  [ "${actual%% *}" = "$expected" ] || die "$name $tag: checksum ${actual%% *}, expected $expected"
  tar -xzf "$into/archive.tar.gz" -C "$into"
}

# A stalled mirror hangs apt-get for good, so every call is bounded and retried.
apt_install() {
  local attempt
  for attempt in $(seq "$APT_ATTEMPTS"); do
    if sudo timeout "$APT_TIMEOUT_SECONDS" apt-get update \
      && sudo timeout "$APT_TIMEOUT_SECONDS" env DEBIAN_FRONTEND=noninteractive apt-get install -y "$@"; then
      return
    fi
    echo "install-tools: apt-get attempt $attempt of $APT_ATTEMPTS failed" >&2
  done
  die "apt-get could not install $*"
}

install_typediagram() {
  npm ls --global "typediagram@$TYPEDIAGRAM_VERSION" >/dev/null 2>&1 && return
  npm install --global "typediagram@$TYPEDIAGRAM_VERSION"
}

install_llvm_cov() {
  [ "$(cargo llvm-cov --version 2>/dev/null || true)" = "cargo-llvm-cov $LLVM_COV_VERSION" ] && return
  fetch_release taiki-e/cargo-llvm-cov "v$LLVM_COV_VERSION" "cargo-llvm-cov-$(host_triple)" "$WORK_DIR"
  mkdir -p "$CARGO_BIN"
  mv "$WORK_DIR"/cargo-llvm-cov* "$CARGO_BIN/"
}

install_kani() {
  case "$(cargo-kani --version 2>/dev/null || true)" in
    *" $KANI_VERSION "*) ;;
    *) cargo install --locked --force kani-verifier --version "$KANI_VERSION" ;;
  esac
  [ -d "$HOME/.kani/kani-$KANI_VERSION" ] || cargo kani setup
}

install_lean() {
  local toolchain elan="$HOME/.elan/bin/elan"
  toolchain="$(cat "$REPO_ROOT/proofs/lean-toolchain")"
  if [ ! -x "$elan" ]; then
    fetch_release leanprover/elan "v$ELAN_VERSION" "elan-$(host_triple)" "$WORK_DIR"
    "$WORK_DIR/elan-init" -y --no-modify-path --default-toolchain none
  fi
  "$elan" toolchain list | grep -qF "$toolchain" || "$elan" toolchain install "$toolchain"
}

install_set() {
  case "$1" in
    typediagram) install_typediagram ;;
    llvm-cov) install_llvm_cov ;;
    kani) install_kani ;;
    lean) install_lean ;;
    headless) apt_install "${HEADLESS_PACKAGES[@]}" ;;
    runner) apt_install "${RUNNER_PACKAGES[@]}" ;;
    all)
      if is_linux; then apt_install "${RUNNER_PACKAGES[@]}" "${HEADLESS_PACKAGES[@]}"; fi
      install_typediagram; install_llvm_cov; install_lean; install_kani
      ;;
    *) die "unknown tool set '$1'" ;;
  esac
}

[ "$#" -gt 0 ] || die "name at least one tool set"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT
for tool_set in "$@"; do install_set "$tool_set"; done
