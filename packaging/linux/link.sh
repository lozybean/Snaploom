#!/usr/bin/env bash
# Specific to this project's release profile (fat LTO, one codegen unit).
set -euo pipefail
objects=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        -o) dest="$2"; shift 2 ;;
        -arch) arch="$2"; shift 2 ;;
        *.o) objects+=("$1"); shift ;;
        *libcompiler_builtins-*.rlib) builtins="$1"; shift ;;
        *) shift ;;
    esac
done
if [[ ${#objects[@]} -ne 1 || -z "${builtins:-}" ]]; then
    echo "Expected the Snaploom release profile and Rust compiler_builtins." >&2
    exit 1
fi
stubs="$(mktemp -d)"
trap 'rm -rf -- "$stubs"' EXIT
python3 "$(dirname "$0")/frameworks.py" "${objects[0]}" "$arch" "$stubs"
lld="$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld/ld64.lld"
"$lld" -arch "$arch" -platform_version macos 14.0 15.1 -dead_strip -adhoc_codesign \
    -o "$dest" "${objects[0]}" "$builtins" "$SNAPLOOM_SYSTEM_TBD" "$stubs"/*.tbd
