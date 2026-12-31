"""Sign an assembled app using the existing personal identity and rcodesign.

No key generation or temporary private keys. Secrets stay outside the checkout.
"""
import argparse
from hashlib import sha256
from pathlib import Path
import plistlib
import struct
import subprocess
import tempfile

SIGNING = Path(__file__).resolve().parent
IDENTIFIER = "local.snaploom.capture"


def validate_identity(identity, password):
    # Extract only the public certificate. macOS requirements use the SHA-1
    # certificate identifier. Separately pin the full certificate via SHA-256.
    pem = subprocess.check_output([
        "openssl", "pkcs12", "-in", identity, "-passin", f"file:{password}",
        "-clcerts", "-nokeys",
    ])
    der = subprocess.check_output(["openssl", "x509", "-outform", "DER"], input=pem)
    if sha256(der).hexdigest().upper() != (SIGNING / "certificate.sha256").read_text().strip():
        raise SystemExit("签名证书与此项目固定的身份不符，已停止打包。")
    # Stop well before an expired certificate can be used in a release.
    subprocess.run(["openssl", "x509", "-noout", "-checkend", "0"], input=pem, check=True)
    return pem


def designated_requirement(identifier, leaf):
    """csreq encoding of 'identifier ID and certificate leaf = H"..."'."""
    def word(n):
        return struct.pack(">I", n)

    def field(data):
        return word(len(data)) + data + bytes(-len(data) % 4)

    # kSecCodeRequirement, expression form, opAnd, opIdent, opAnchorHash (slot 0).
    expression = word(1) + word(6) + word(2) + field(identifier.encode())
    expression += word(4) + word(0) + field(leaf)
    return word(0xFADE0C00) + word(8 + len(expression)) + expression


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--identity-dir", type=Path, required=True)
    parser.add_argument("--rcodesign", default="rcodesign")
    args = parser.parse_args()
    contents = args.app / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if (info["CFBundleIdentifier"], info["CFBundleExecutable"]) != (IDENTIFIER, "Snaploom"):
        raise SystemExit("应用标识或可执行文件名被修改，已停止打包。")
    key = args.identity_dir / "Snaploom-Personal.p12"
    password = args.identity_dir / "password.txt"
    if not key.is_file() or not password.is_file():
        raise SystemExit("找不到原有签名身份，已停止打包。")
    for secret in (key, password):
        if secret.resolve().is_relative_to(SIGNING.parent) or secret.stat().st_mode & 0o077:
            raise SystemExit("签名文件须放在项目以外，并仅允许当前用户读取。")
    pem = validate_identity(key, password)
    leaf = bytes.fromhex((SIGNING / "certificate.sha1").read_text())
    fingerprint = subprocess.check_output(
        ["openssl", "x509", "-noout", "-fingerprint", "-sha1"], input=pem
    ).decode().split("=")[1].replace(":", "").strip()
    if bytes.fromhex(fingerprint) != leaf:
        raise SystemExit("证书标识不一致。")
    with tempfile.TemporaryDirectory() as temp:
        req = Path(temp) / "designated.bin"
        req.write_bytes(designated_requirement(IDENTIFIER, leaf))
        subprocess.run([
            args.rcodesign, "sign", "--p12-file", key, "--p12-password-file", password,
            "--code-requirements-file", req, "--code-signature-flags", "runtime",
            "--entitlements-xml-file", SIGNING.parent / "resources/Snaploom.entitlements",
            "--timestamp-url", "none", args.app,
        ], check=True)
    binary = contents / "MacOS/Snaploom"
    subprocess.run([args.rcodesign, "verify", binary], check=True)
    print("Snaploom", info["CFBundleShortVersionString"], "signed with", fingerprint)


if __name__ == "__main__":
    main()
