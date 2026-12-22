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
##   toolchains   Rust, Node, Java and make, for a machine without them (Linux)
##   all          every set this machine supports, except toolchains
##
## A tool already present at the pinned version is left alone.

set -euo pipefail

TYPEDIAGRAM_VERSION=0.11.0
LLVM_COV_VERSION=0.9.4
KANI_VERSION=0.68.0
ELAN_VERSION=4.5.0
NODE_VERSION=22.24.0
RUSTUP_VERSION=1.29.4
JAVA_VERSION=21
HEADLESS_PACKAGES=(xvfb dbus dbus-x11)
# The two libraries bring in everything VS Code links that a runner has through Chrome.
RUNNER_PACKAGES=(build-essential git-lfs jq libasound2t64 libgtk-3-0t64 time unzip zip)
APT_ATTEMPTS=3
APT_TIMEOUT_SECONDS=150

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CARGO_BIN="${CARGO_HOME:-$HOME/.cargo}/bin"

die() { echo "install-tools: $*" >&2; exit 1; }

as_root() { if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi; }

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

# The SHA-256 published for each download.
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
    node-x86_64-unknown-linux-gnu) echo d97f6cf3dcda8aac8401ffc168b0e6b6debb387a10816752e40e4bc88de33fa2 ;;
    node-aarch64-unknown-linux-gnu) echo 2c80687029b236cb3db838be270e061391b6cee0bf32ac9aa303a3f15c405152 ;;
    rustup-x86_64-unknown-linux-gnu) echo dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13 ;;
    rustup-aarch64-unknown-linux-gnu) echo 62688ed6e38d7331725d3d7d6029811188350be85d74f07f6edf22929a8a9125 ;;
    *) die "no pinned checksum for $1" ;;
  esac
}

# Downloads a file and keeps it only when its checksum matches the pinned one.
fetch() {
  local name="$1" url="$2" file="$3" expected actual
  expected="$(archive_sha256 "$name")"
  curl -fsSL --retry 3 -o "$file" "$url"
  if command -v sha256sum >/dev/null; then
    actual="$(sha256sum < "$file")"
  else
    actual="$(shasum -a 256 < "$file")"
  fi
  [ "${actual%% *}" = "$expected" ] || die "$name: checksum ${actual%% *}, expected $expected"
}

# Unpacks a GitHub release archive into a folder of its own in WORK_DIR.
fetch_release() {
  local repo="$1" tag="$2" name="$3"
  fetch "$name" "https://github.com/$repo/releases/download/$tag/$name.tar.gz" "$WORK_DIR/$name.tar.gz"
  mkdir "$WORK_DIR/$name"
  tar -xzf "$WORK_DIR/$name.tar.gz" -C "$WORK_DIR/$name"
}

apt_installed() {
  local package
  for package in "$@"; do
    [ "$(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null || true)" = installed ] || return 1
  done
}

# A stalled mirror hangs apt-get for good, so every call is bounded and retried.
apt_install() {
  local attempt
  apt_installed "$@" && return
  for attempt in $(seq "$APT_ATTEMPTS"); do
    if as_root timeout "$APT_TIMEOUT_SECONDS" apt-get update \
      && as_root timeout "$APT_TIMEOUT_SECONDS" env DEBIAN_FRONTEND=noninteractive apt-get install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold "$@"; then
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
  fetch_release taiki-e/cargo-llvm-cov "v$LLVM_COV_VERSION" "cargo-llvm-cov-$(host_triple)"
  mkdir -p "$CARGO_BIN"
  mv "$WORK_DIR/cargo-llvm-cov-$(host_triple)"/cargo-llvm-cov* "$CARGO_BIN/"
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
    fetch_release leanprover/elan "v$ELAN_VERSION" "elan-$(host_triple)"
    "$WORK_DIR/elan-$(host_triple)/elan-init" -y --no-modify-path --default-toolchain none
  fi
  "$elan" toolchain list | grep -qF "$toolchain" || "$elan" toolchain install "$toolchain"
}

install_node() {
  local arch=x64
  case "$(node --version 2>/dev/null || true)" in "v${NODE_VERSION%%.*}."*) return ;; esac
  [ "$(uname -m)" = x86_64 ] || arch=arm64
  fetch "node-$(host_triple)" "https://nodejs.org/dist/v$NODE_VERSION/node-v$NODE_VERSION-linux-$arch.tar.xz" "$WORK_DIR/node.tar.xz"
  as_root tar -xJf "$WORK_DIR/node.tar.xz" -C /usr/local --strip-components=1 --no-same-owner
}

install_rust() {
  local channel installed
  channel="$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$REPO_ROOT/rust-toolchain.toml")"
  if ! command -v rustup >/dev/null; then
    fetch "rustup-$(host_triple)" "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/$(host_triple)/rustup-init" "$WORK_DIR/rustup-init"
    chmod +x "$WORK_DIR/rustup-init"
    "$WORK_DIR/rustup-init" -y --no-modify-path --profile minimal --default-toolchain "$channel"
  fi
  installed="$(rustup toolchain list)"
  case "$installed" in *"$channel-"*) ;; *) rustup toolchain install "$channel" --profile minimal ;; esac
}

install_toolchains() {
  local java packages=(ca-certificates curl make xz-utils "${RUNNER_PACKAGES[@]}" "${HEADLESS_PACKAGES[@]}")
  is_linux || die "toolchains are installed on Linux only"
  java="$(java -version 2>&1 || true)"
  case "$java" in *"version \"$JAVA_VERSION"[.\"]*) ;; *) packages+=("openjdk-$JAVA_VERSION-jdk-headless") ;; esac
  apt_install "${packages[@]}"
  in_parallel install_node install_rust
}

# Runs installers side by side and fails when any of them fails.
in_parallel() {
  local installer pid pids=() failed=0
  for installer in "$@"; do "$installer" & pids+=("$!"); done
  for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
  [ "$failed" = 0 ] || die "a tool above failed to install"
}

install_set() {
  case "$1" in
    typediagram) install_typediagram ;;
    llvm-cov) install_llvm_cov ;;
    kani) install_kani ;;
    lean) install_lean ;;
    headless) apt_install "${HEADLESS_PACKAGES[@]}" ;;
    runner) apt_install "${RUNNER_PACKAGES[@]}" ;;
    toolchains) install_toolchains ;;
    all)
      if is_linux; then apt_install "${RUNNER_PACKAGES[@]}" "${HEADLESS_PACKAGES[@]}"; fi
      in_parallel install_typediagram install_llvm_cov install_lean install_kani
      ;;
    *) die "unknown tool set '$1'" ;;
  esac
}

[ "$#" -gt 0 ] || die "name at least one tool set"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT
export PATH="$CARGO_BIN:$PATH"
for tool_set in "$@"; do install_set "$tool_set"; done
