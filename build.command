#!/bin/bash
# Run on the destination Mac. The original signing identity must be in Keychain.
set -euo pipefail
cd "$(dirname "$0")"
case "${1:-}" in
    "") arch="$(uname -m)" ;;
    --universal) arch=universal ;;
    -h|--help) echo "用法：bash build.command [--universal]"; exit 0 ;;
    *) echo "用法：bash build.command [--universal]" >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || exit 2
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
bundle_id=local.snaploom.capture
identity="$(cat signing/certificate.sha1)"
expected="$(cat signing/certificate.sha256)"
[[ "$identity" =~ ^[A-F0-9]{40}$ && "$expected" =~ ^[A-F0-9]{64}$ ]] || exit 1
if ! security find-identity -p codesigning | grep -F "$identity" >/dev/null; then
    echo "钥匙串缺少原有个人签名和私钥。请先导入个人备份。为保留升级身份，已停止构建。" >&2
    exit 1
fi
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="$PWD/target"
cargo test --locked --lib --test recording --test qr
if [[ "$arch" == universal ]]; then
    cargo build --locked --release --bin snaploom \
        --target aarch64-apple-darwin --target x86_64-apple-darwin
else
    cargo build --locked --release --bin snaploom
fi
mkdir -p dist
stage="$(mktemp -d "$PWD/dist/.package.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
mkdir -p "$stage/volume"
app="$stage/volume/Snaploom.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
bin="$app/Contents/MacOS/Snaploom"
if [[ "$arch" == universal ]]; then
    xcrun lipo -create target/aarch64-apple-darwin/release/snaploom \
        target/x86_64-apple-darwin/release/snaploom -output "$bin"
    xcrun lipo "$bin" -verify_arch arm64 x86_64
    chmod 755 "$bin"
else
    install -m 755 target/release/snaploom "$bin"
fi
install -m 644 resources/Info.plist "$app/Contents/Info.plist"
install -m 644 resources/Snaploom.icns "$app/Contents/Resources/Snaploom.icns"
plist="$app/Contents/Info.plist"
plutil -lint "$plist"
[[ "$(plutil -extract CFBundleIdentifier raw "$plist")" == "$bundle_id" ]]
version="$(plutil -extract CFBundleShortVersionString raw "$plist")"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
requirement="identifier \"$bundle_id\" and certificate leaf = H\"$identity\""
codesign --force --sign "$identity" --timestamp=none --options runtime \
    --requirements "=designated => $requirement" "$app"
codesign --verify --all-architectures --strict --verbose=2 -R="$requirement" "$app"
(cd "$stage" && codesign -d --extract-certificates "$app")
actual="$(shasum -a 256 "$stage/codesign0" | awk '{print toupper($1)}')"
[[ "$actual" == "$expected" ]] || { echo "签名身份异常，已停止打包。" >&2; exit 1; }
ln -s /Applications "$stage/volume/Applications"
install -m 644 resources/Install.txt "$stage/volume/安装说明.txt"
install -m 644 THIRD-PARTY.txt "$stage/volume/THIRD-PARTY.txt"
dmg="Snaploom-$version-macOS-$arch.dmg"
hdiutil create -quiet -fs HFS+ -volname Snaploom -srcfolder "$stage/volume" -format ULFO "$stage/$dmg"
codesign --force --sign "$identity" --identifier "$bundle_id.dmg" --timestamp=none "$stage/$dmg"
codesign --verify --verbose=2 -R="certificate leaf = H\"$identity\"" "$stage/$dmg"
hdiutil verify "$stage/$dmg"
mv -f "$stage/$dmg" "dist/$dmg"
echo "已生成 $PWD/dist/$dmg"
