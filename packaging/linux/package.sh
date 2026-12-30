#!/usr/bin/env bash
# Create an isolated signed DMG from source. Never package the checkout itself.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ $# -ne 1 || ! -d "$1" ]]; then
    echo 'Usage: bash packaging/linux/package.sh "$HOME/.snaploom-signing"' >&2
    exit 2
fi
identity="$(realpath "$1")"
tool="${RCODESIGN:-rcodesign}"
sevenzip="${SEVENZIP:-7zz}"
for command in "$tool" "$sevenzip" openssl python3 cargo; do
    command -v "$command" >/dev/null || { echo "Missing $command" >&2; exit 1; }
done
version="$(python3 -c 'import plistlib; print(plistlib.load(open("resources/Info.plist","rb"))["CFBundleShortVersionString"])')"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
dmg="Snaploom-$version-macOS.dmg"
bash packaging/linux/cross-build.sh
mkdir -p dist
stage="$(mktemp -d "$PWD/dist/.package.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
volume="$stage/volume"
app="$volume/Snaploom.app"
bin="$app/Contents/MacOS/Snaploom"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 644 resources/Info.plist "$app/Contents/Info.plist"
install -m 644 resources/Snaploom.icns "$app/Contents/Resources/Snaploom.icns"
"$tool" macho-universal-create --output "$bin" \
    target/aarch64-apple-darwin/release/snaploom target/x86_64-apple-darwin/release/snaploom
chmod 755 "$bin"
python3 signing/sign.py "$app" --identity-dir "$identity" --rcodesign "$tool"
install -m 644 resources/Install.txt "$volume/安装说明.txt"
install -m 644 THIRD-PARTY.txt "$volume/开源许可.txt"
python3 packaging/linux/layout.py "$volume"
SNAPLOOM_COMPRESSION=lzfse cargo run --locked --manifest-path packaging/linux/Cargo.toml \
    --target-dir "$PWD/target/packaging" -- "$volume" "$stage/unsigned.dmg"
"$tool" sign --binary-identifier local.snaploom.capture.dmg \
    --p12-file "$identity/Snaploom-Personal.p12" --p12-password-file "$identity/password.txt" \
    --timestamp-url none "$stage/unsigned.dmg" "$stage/$dmg"
python3 packaging/linux/verify_dmg.py "$stage/$dmg"
"$sevenzip" t "$stage/$dmg"
"$sevenzip" x "-o$stage/check" "$stage/$dmg" 'Snaploom/Snaploom.app/*' \
    'Snaploom/安装说明.txt' 'Snaploom/开源许可.txt'
extracted="$stage/check/Snaploom"
diff -r "$app" "$extracted/Snaploom.app"
cmp resources/Install.txt "$extracted/安装说明.txt"
cmp THIRD-PARTY.txt "$extracted/开源许可.txt"
python3 signing/test_upgrade.py "$extracted/Snaploom.app" --identity-dir "$identity" --rcodesign "$tool"
mv -f "$stage/$dmg" "dist/$dmg"
echo "Created $PWD/dist/$dmg"
