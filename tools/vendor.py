#!/usr/bin/env python3
"""Regenerate deterministic source archives from checksum-pinned upstream tags."""
import gzip
import hashlib
import io
from pathlib import Path
import tarfile
import urllib.request

RELEASES = {
    "26.02.0": "7a265e1cd58b317d8c9175816a54e0ab14199c21d81eb779047d7088fca52ae4",
    "26.07.0": "57822c1a74dcb83d76ff1f671e1b4fae2e7614e8194a5adb9f20661e0e9421dd",
}
DEST = Path(__file__).resolve().parents[1] / "gpac-src/vendor"

for version, checksum in RELEASES.items():
    url = f"https://codeload.github.com/gpac/gpac/tar.gz/refs/tags/v{version}"
    data = urllib.request.urlopen(url).read()
    if hashlib.sha256(data).hexdigest() != checksum:
        raise ValueError(f"upstream checksum mismatch for {version}")
    DEST.mkdir(parents=True, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(data)) as upstream:
        with (DEST / f"gpac-{version}.tar.gz").open("wb") as output:
            with gzip.GzipFile(fileobj=output, mode="wb", filename="", mtime=0) as compressed:
                with tarfile.open(fileobj=compressed, mode="w") as archive:
                    for member in sorted(upstream.getmembers(), key=lambda m: m.name):
                        name = member.name.partition("/")[2]
                        if not member.isfile() or not (
                            name.startswith(("include/", "src/", "modules/dektec_out/"))
                            or name in ("COPYING", "COPYING.LESSER", "AUTHORS")
                        ):
                            continue
                        content = upstream.extractfile(member).read()
                        if name == "src/utils/os_divers.c":
                            content = content.replace(b"<WinSock2.h>", b"<winsock2.h>")
                        entry = tarfile.TarInfo(name)
                        entry.mode = 0o644
                        entry.size = len(content)
                        archive.addfile(entry, io.BytesIO(content))
    print(f"Vendored {version}")
