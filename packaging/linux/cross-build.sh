#!/usr/bin/env bash
# Reproduce the Linux release build without modifying Cargo's default linker.
set -euo pipefail
cd "$(dirname "$0")/../.."
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="$PWD/target"
export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="$PWD/packaging/linux/link.sh"
export CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER="$PWD/packaging/linux/link.sh"
export SNAPLOOM_SYSTEM_TBD
SNAPLOOM_SYSTEM_TBD="$(python3 -c 'from pathlib import Path; import ziglang; print(Path(ziglang.__file__).parent / "lib/libc/darwin/libSystem.tbd")')"
test -r "$SNAPLOOM_SYSTEM_TBD"
cargo test --locked --release --lib --test recording --test qr
cargo build --locked --release --bin snaploom \
    --target aarch64-apple-darwin --target x86_64-apple-darwin
