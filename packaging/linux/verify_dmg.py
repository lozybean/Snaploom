"""Check the DMG payload hash, detached CMS signature and pinned certificate."""
from hashlib import sha256
from pathlib import Path
import struct
import subprocess
import sys
import tempfile


def verify(path):
    data = path.read_bytes()
    if data[-512:-508] != b"koly":
        raise ValueError("Not a UDIF disk image")
    start, length = struct.unpack_from(">QQ", data, len(data) - 512 + 296)
    blob = data[start:start + length]
    magic, size, count = struct.unpack_from(">III", blob)
    if magic != 0xFADE0CC0 or size != length or len(blob) != length:
        raise ValueError("Missing or invalid disk image signature")
    entries = {}
    for index in range(count):
        slot, offset = struct.unpack_from(">II", blob, 12 + 8 * index)
        size, = struct.unpack_from(">I", blob, offset + 4)
        entries[slot] = blob[offset:offset + size]
    directory = entries[0]
    hashes, = struct.unpack_from(">I", directory, 16)
    if sha256(data[:start]).digest() != directory[hashes:hashes + 32]:
        raise ValueError("DMG payload hash mismatch")
    with tempfile.TemporaryDirectory() as folder:
        content = Path(folder) / "directory.bin"
        signer = Path(folder) / "leaf.pem"
        content.write_bytes(directory)
        subprocess.run([
            "openssl", "cms", "-verify", "-noverify", "-binary", "-inform", "DER",
            "-content", content, "-signer", signer,
        ], input=entries[0x10000][8:], stdout=subprocess.DEVNULL, check=True)
        certificate = subprocess.check_output(["openssl", "x509", "-in", signer, "-outform", "DER"])
        pin = Path(__file__).resolve().parents[2] / "signing/certificate.sha256"
        if sha256(certificate).hexdigest().upper() != pin.read_text().strip():
            raise ValueError("Unexpected DMG signing identity")
    print("Verified DMG and pinned signing identity")


if __name__ == "__main__":
    verify(Path(sys.argv[1]))
