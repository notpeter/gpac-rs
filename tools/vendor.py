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
                        if version == "26.07.0" and name == "src/isomedia/isom_store.c":
                            # Dispatch buffered media before fast-start insertion.
                            # Otherwise short outputs send moov before opening the sink.
                            old = b"""			//write as non-seekable
			e = WriteFlat(&mw, 0, movie->editFileMap->bs, GF_TRUE, GF_FALSE, moov_bs);
"""
                            assert content.count(old) == 1
                            content = content.replace(old, b"""			//write as non-seekable
			if (moov_bs) gf_bs_prevent_dispatch(movie->editFileMap->bs, GF_TRUE);
			e = WriteFlat(&mw, 0, movie->editFileMap->bs, GF_TRUE, GF_FALSE, moov_bs);
			//Release buffered media before dispatching out-of-band patches.
			if (moov_bs) gf_bs_prevent_dispatch(movie->editFileMap->bs, GF_FALSE);
""")
                        if version == "26.02.0" and name == "src/utils/os_config_init.c":
                            # Backport the native FreeBSD lookup from 26.07.0.
                            # /proc/self/exe is Linux-only; readlink's -1 became
                            # UINT32_MAX and indexed past the path buffer.
                            content = content.replace(
                                b"#include <gpac/config_file.h>\n",
                                b"#include <gpac/config_file.h>\n"
                                b"#if defined(__FreeBSD__)\n"
                                b"#include <sys/sysctl.h>\n#endif\n",
                            )
                            old = b"#elif defined(GPAC_CONFIG_LINUX) || defined(__FreeBSD__)\n"
                            assert content.count(old) == 1
                            content = content.replace(old, b"""#elif defined(__FreeBSD__)
		/* gpac-src 2026-11-28: backport native FreeBSD executable lookup. */
		{
			int mib[4] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
			size_t sz = GF_MAX_PATH;
			if (sysctl(mib, 4, file_path, &sz, NULL, 0) == 0) {
				sep = strrchr(file_path, '/');
				if (sep) sep[0] = 0;
				return 1;
			}
			return 0;
		}

#elif defined(GPAC_CONFIG_LINUX)
""")
                        entry = tarfile.TarInfo(name)
                        entry.mode = 0o644
                        entry.size = len(content)
                        archive.addfile(entry, io.BytesIO(content))
    print(f"Vendored {version}")
