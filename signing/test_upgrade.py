"""Exercise the signing workflow on copies. Never modify the supplied app."""
import argparse
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import sys
import tempfile

from sign import SIGNING, IDENTIFIER, designated_requirement


def run(*cmd):
    return subprocess.check_output(cmd)


def inspect(app, tool, temp):
    contents = app / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if info["CFBundleIdentifier"] != IDENTIFIER:
        raise ValueError("unexpected application identifier")
    binary = contents / "MacOS/Snaploom"
    subprocess.run([tool, "verify", binary], check=True)
    magic, count = struct.unpack(">II", binary.read_bytes()[:8])
    if magic != 0xCAFEBABE:
        count = 1
    leaf = (SIGNING / "certificate.sha1").read_text().strip().lower()
    pinned = (SIGNING / "certificate.sha256").read_text().strip().lower()
    req = temp / "requirement.bin"
    req.write_bytes(designated_requirement(IDENTIFIER, bytes.fromhex(leaf)))
    expected = run(tool, "parse-code-signing-requirement", req).decode().strip()
    for index in range(count):
        def extract(kind):
            return run(tool, "extract", "--universal-index", str(index), kind, binary)
        if extract("requirements").decode().strip() != "designated(3) => " + expected:
            raise ValueError("designated requirement changed")
        cms = temp / "signature.der"
        cd = temp / "code-directory.bin"
        signer = temp / "signer.pem"
        cms.write_bytes(extract("cms-raw"))
        cd.write_bytes(extract("code-directory-raw"))
        # Validate CMS over this slice's actual CodeDirectory, then pin the
        # signer explicitly instead of requesting a public CA trust chain.
        subprocess.run([
            "openssl", "cms", "-verify", "-binary", "-inform", "DER", "-noverify",
            "-in", cms, "-content", cd, "-signer", signer,
        ], check=True, stdout=subprocess.DEVNULL)
        digest = run("openssl", "x509", "-in", signer, "-noout", "-sha256", "-fingerprint")
        if digest.decode().split("=")[1].strip().replace(":", "").lower() != pinned:
            raise ValueError("signer mismatch")
    print(f"{count} slice(s) have the expected identity and requirement")
    return extract("code-directory-raw")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--identity-dir", type=Path, required=True)
    parser.add_argument("--rcodesign", default="rcodesign")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as path:
        temp = Path(path)
        before = inspect(args.app, args.rcodesign, temp)
        clone = temp / "Snaploom.app"
        shutil.copytree(args.app, clone)
        plist = clone / "Contents/Info.plist"
        info = plistlib.loads(plist.read_bytes())
        info["CFBundleVersion"] = str(int(info["CFBundleVersion"]) + 1)
        info["CFBundleShortVersionString"] = "99.0.0"
        plist.write_bytes(plistlib.dumps(info))
        cmd = [sys.executable, SIGNING / "sign.py", clone, "--rcodesign", args.rcodesign,
               "--identity-dir"]
        failed = subprocess.run(cmd + [temp / "absent"], capture_output=True)
        if not failed.returncode or "找不到原有签名身份" not in failed.stderr.decode():
            raise ValueError("missing-key guard failed")
        subprocess.run(cmd + [args.identity_dir], check=True)
        after = inspect(clone, args.rcodesign, temp)
        if before == after:
            raise ValueError("the tested build did not change")
        info["CFBundleIdentifier"] = "invalid.example"
        plist.write_bytes(plistlib.dumps(info))
        failed = subprocess.run(cmd + [args.identity_dir], capture_output=True)
        if not failed.returncode or "应用标识" not in failed.stderr.decode():
            raise ValueError("identifier guard failed")
        print("PASS: changed build, stable signature identity, rejected missing key and wrong ID.")


if __name__ == "__main__":
    main()
