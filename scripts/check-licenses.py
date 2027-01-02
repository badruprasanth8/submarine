#!/usr/bin/env python3
import json
import subprocess
import sys

ALLOWED = {
    "(MIT OR Apache-2.0) AND Unicode-3.0",
    "BlueOak-1.0.0 OR MIT OR Apache-2.0",
    "0BSD OR Apache-2.0",
    "Apache-2.0",
    "Apache-2.0 OR MIT",
    "Apache-2.0/MIT",
    "BSD-2-Clause OR MIT OR Apache-2.0",
    "BSD-3-Clause",
    "BSD-3-Clause OR MIT OR Apache-2.0",
    "ISC",
    "MIT",
    "MIT OR Apache-2.0",
    "MIT OR Apache-2.0 OR LGPL-2.1-or-later",
    "MIT/Apache-2.0",
    "Unlicense OR MIT",
    "Unlicense",  # public-domain dedication (ksni tray library)
    "Unlicense/MIT",
    # GUI stack (egui/winit/eframe) permissive licenses.
    "0BSD OR MIT OR Apache-2.0",
    "Apache-2.0 AND MIT",
    "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
    # Apache-2.0 WITH LLVM-exception is the same permissive license with an
    # explicit binary-attribution exception, standard across the Rust
    # compiler ecosystem; it imposes no copyleft. Reviewed 2026-12-31 for
    # ar_archive_writer, pulled in by the DeepFilterNet/tract stack.
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause OR Apache-2.0 OR MIT",
    "BSD-3-Clause OR Apache-2.0",
    "BSL-1.0",
    "CC0-1.0",
    "(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0",
    "MIT / Apache-2.0",
    "MIT OR Apache-2.0 OR Zlib",
    "MIT OR Zlib OR Apache-2.0",
    "Unicode-3.0",
    # MPL-2.0 is weak copyleft at the file level: using unmodified MPL
    # dependencies is permitted in any project, proprietary included;
    # only edits to the MPL files themselves must be republished, and we
    # vendor nothing. Reviewed 2026-12-30 for the symphonia audio-decode
    # stack used by studio mode.
    "MPL-2.0",
    # encoding_rs: both permissive terms apply; no copyleft content.
    "(Apache-2.0 OR MIT) AND BSD-3-Clause",
    "Zlib",
    "Zlib OR Apache-2.0 OR MIT",
}

output = subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked"],
    text=True,
    stderr=subprocess.DEVNULL,
)
metadata = json.loads(output)
problems = []
for package in metadata["packages"]:
    license_expression = package.get("license") or "UNKNOWN"
    if license_expression not in ALLOWED:
        problems.append(f"{package['name']} {package['version']}: {license_expression}")

if problems:
    print("Disallowed or unreviewed dependency licenses:")
    print("\n".join(sorted(problems)))
    sys.exit(1)
print(f"license check passed for {len(metadata['packages'])} packages")
