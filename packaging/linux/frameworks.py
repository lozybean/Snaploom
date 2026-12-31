"""Emit temporary TAPI stubs for the macOS frameworks used by this release.

The imports come from the final cross-compiled LTO object. This does not check
symbol availability on macOS. Also build with Apple's SDK on a Mac.
"""
from pathlib import Path
import struct
import sys


def imports(data):
    if data[:4] != b"\xcf\xfa\xed\xfe":
        raise ValueError("Expected a little-endian Mach-O 64 object")
    pos = 32
    commands, = struct.unpack_from("<I", data, 16)
    for _ in range(commands):
        kind, size = struct.unpack_from("<II", data, pos)
        if kind == 2:  # LC_SYMTAB
            offset, count, strings, length = struct.unpack_from("<IIII", data, pos + 8)
            for index in range(count):
                name, flags = struct.unpack_from("<IB", data, offset + index * 16)
                if flags & 0x0E == 0:  # N_UNDF
                    end = data.index(0, strings + name, strings + length)
                    yield data[strings + name:end].decode()
        pos += size


groups = {
    "ApplicationServices": ("_AX", "_kAX"),
    "UniformTypeIdentifiers": ("_UTType",),
    "Vision": ("_OBJC_CLASS_$_VN", "_VN"),
    "ServiceManagement": ("_OBJC_CLASS_$_SM", "_SM"),
    "CoreFoundation": ("_CF", "_kCF"),
    "CoreGraphics": ("_CG", "_kCG"),
    "CoreMedia": ("_CM",),
    "CoreVideo": ("_CV",),
    "AVFoundation": ("_AVMedia", "_AVFileType", "_AVVideo", "_OBJC_CLASS_$_AV"),
    "AVFAudio": ("_AVFormatIDKey", "_AVSampleRateKey", "_AVNumberOfChannelsKey",
                 "_AVEncoderBitRateKey", "_AVLinearPCM"),
    "libobjc": ("_objc", "_object_", "_class_", "_ivar_", "_sel_"),
    "AppKit": ("_NS",),
    "Carbon": (
        "_GetApplicationEventTarget", "_GetEventParameter", "_InstallEventHandler",
        "_RegisterEventHotKey", "_UnregisterEventHotKey",
    ),
    "Foundation": ("_OBJC_CLASS_$_NSObject",),
    "ScreenCaptureKit": ("_SCStreamFrameInfoStatus",),
}

symbols = set(imports(Path(sys.argv[1]).read_bytes()))
arch = sys.argv[2]
folder = Path(sys.argv[3])
for name, prefix in groups.items():
    exports = sorted(s for s in symbols if s.startswith(prefix))
    if not exports:
        exports = list(prefix)  # Keep the original framework load commands.
    version = "C" if name in ("Foundation", "AppKit") else "A"
    path = f"/System/Library/Frameworks/{name}.framework/Versions/{version}/{name}"
    if name == "libobjc":
        path = "/usr/lib/libobjc.A.dylib"
    (folder / (name + ".tbd")).write_text(f"""--- !tapi-tbd
tbd-version: 4
targets: [ {arch}-macos ]
install-name: '{path}'
exports:
  - targets: [ {arch}-macos ]
    symbols: [ {', '.join(exports)} ]
...
""")
