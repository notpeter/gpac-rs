# Vendored GPAC sources

| Tag | Upstream commit |
|---|---|
| v26.02.0 | `118e60a905878e56dc4f9c5b309143c5f447c702` |
| v26.07.0 | `a07cbfff238a331233e11e916f9fb185d5da8604` |

Source: https://github.com/gpac/gpac (LGPL-2.1-or-later; notices retained).

`python3 tools/vendor.py` at the repository root downloads the two official tag
archives, verifies their SHA-256 checksums, and writes deterministic gzip/tar
subsets. Only maintainer regeneration uses the network; consumers use these
included archives. The script retains `include/`, `src/`, `modules/dektec_out/`,
and root license/author notices, with normalized ordering, metadata and timestamps.

Source modifications, reproduced by the script:

- Normalize `<WinSock2.h>` to `<winsock2.h>` in `src/utils/os_divers.c` for
  case-sensitive MinGW cross-compilation.
- Backport the native FreeBSD `sysctl(KERN_PROC_PATHNAME)` lookup from 26.07.0
  into 26.02.0's `src/utils/os_config_init.c`. The older implementation uses
  Linux's `/proc/self/exe` and converts `readlink` failure to an unsigned buffer
  index, crashing during initialization on FreeBSD without Linux procfs.

Build output replaces `configuration.h` and supplies `revision.h`. QuickJS
sources/headers remain in the source subset but its objects are not compiled.
