#!/bin/bash
# Run on the destination Mac. No administrator privileges are needed.
set -euo pipefail
cd "$(dirname "$0")"
if [[ "$(uname -s)" != Darwin ]]; then
    echo "请在 macOS 14 或更高版本运行此脚本。" >&2
    exit 1
fi
export PATH="$HOME/.cargo/bin:$PATH"
if ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1; then
    echo "需要 Xcode 命令行工具。请先运行 xcode-select --install。" >&2
    exit 1
fi
if ! command -v cargo >/dev/null; then
    echo "需要 Rust 1.89 或更新版本。安装说明见 https://rustup.rs/" >&2
    exit 1
fi
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="$PWD/target"
cargo test --locked --lib
cargo build --locked --release --bin snaploom
app="$PWD/dist/Snaploom.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 target/release/snaploom "$app/Contents/MacOS/Snaploom"
install -m 644 resources/Info.plist "$app/Contents/Info.plist"
install -m 644 resources/Snaploom.icns "$app/Contents/Resources/Snaploom.icns"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict --verbose=2 "$app"
echo "已生成 $app"
echo "请把 Snaploom.app 移到「应用程序」文件夹，再打开并授予录屏权限。"
