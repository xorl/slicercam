#!/usr/bin/env bash
# Builds SlicerCam from source on macOS (and Linux, which is untested).
#
#   scripts/build.sh               build target/release/slicercam
#   scripts/build.sh --run         build, then start it
#   scripts/build.sh --installer   macOS: also build the bundled ffmpeg and make the .dmg in target/packages
#
# Needs Rust (https://rustup.rs); on macOS also the Xcode command line tools (xcode-select --install).
# The right Rust version is picked up from rust-toolchain.toml. The first build compiles 600+ crates
# and takes a while; later builds take under a minute.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() { sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; }
installer=0
run=0
for arg in "$@"; do
  case $arg in
    --installer) installer=1 ;;
    --run) run=1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown option: $arg" >&2; usage; exit 2 ;;
  esac
done

# cargo: on the PATH, or where rustup puts it
if ! command -v cargo >/dev/null 2>&1; then
  if [[ -x $HOME/.cargo/bin/cargo ]]; then
    export PATH="$HOME/.cargo/bin:$PATH"
  else
    echo "Rust is not installed. Get it from https://rustup.rs, then run this again." >&2
    exit 1
  fi
fi

echo "Building SlicerCam (release)..."
cargo build --release
echo "Built $(pwd)/target/release/slicercam"

if (( installer )); then
  if [[ $(uname) != Darwin ]]; then
    echo "Installers are made on macOS (.dmg) and Windows (scripts/build.ps1 -Installer); there is none for Linux yet." >&2
    exit 1
  fi
  # the .dmg bundles a small ffmpeg for the network camera, built from pinned source
  host=$(rustc -vV | sed -n 's/^host: //p')
  bash scripts/build-ffmpeg.sh "$host"
  if ! command -v cargo-packager >/dev/null 2>&1; then
    echo "Installing cargo-packager..."
    cargo install cargo-packager --version 0.11.8 --locked
  fi
  echo "Making the .dmg..."
  cargo packager --release --formats dmg
  echo "The .dmg is in target/packages"
fi

if (( run )); then
  exec target/release/slicercam
fi
