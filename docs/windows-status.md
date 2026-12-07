# Windows status

Measured on a local Windows Server 2025 VM (x86_64) against the official
Kitware CMake 4.1.0 Windows release (`C:\cmake-4.1.0`). The VM is not
always available (it shares the host's memory), so the newest fixes below
are recorded as unverified until the next Windows run.

## Differential harnesses

- `scripts/difftest.py`: 1,459 / 1,459.
- `scripts/clitest.py`: 641 / 642; the one failure (a preset
  `${hostSystemName}` macro) is fixed in 71be1f9. Two cases are skipped: an
  argument Windows cannot pass, and one where the Kitware binary crashes.

## Generators, configured, built and tested (`scripts/nmakediff.py`)

Each side configures the same project, builds it with the make program its
own configure selected (`CMAKE_MAKE_PROGRAM`) and runs `ctest`. Generated
files (including CMake-written `.rsp` response files), exit codes and
`ctest` output are compared.

| Generator | Result | Commit |
| --- | --- | --- |
| Visual Studio 17 2022 | 27 / 27 (full VS corpus); 13 / 13 (legacy-VS set) | `c4417869` |
| Visual Studio 16 2019 | 13 / 13 | `c4417869` |
| Visual Studio 15 2017 | 13 / 13 | `c4417869` |
| Visual Studio 14 2015 | 13 / 13 | `c4417869` |
| MinGW Makefiles (mingw32-make, GCC 16.2 UCRT64) | 10 / 10 | `c4417869` |
| MSYS Makefiles (MSYS make and GCC) | fixed in `dc9b3173`, not yet re-run | |
| NMake Makefiles / NMake Makefiles JOM (MSVC) | fixed in `dc9b3173`, not yet re-run | |
| Ninja (MSVC) | fixed in `dc9b3173`, not yet re-run | |

Notes on the environment:

- The VM's Visual Studio 2017 Build Tools install is incomplete (the
  installer reports state 13). Like upstream, the port asks the Setup
  Configuration API for complete instances only (`EnumInstances`), so both
  sides report "could not find any instance of Visual Studio". Visual
  Studio 2015 is not installed; both sides fail the same way there too.
- The oracle install has `cmake-gui.exe` next to `cmake.exe`, which makes
  Makefile and Ninja trees record `CMAKE_EDIT_COMMAND`. The comparison
  copies the same file next to the candidate.

## Fixed by the last Windows runs

- `fe2b85b2`: complete Visual Studio instances only (`EnumInstances`); the
  vswhere fallback runs only when the COM API is unavailable.
- `c4417869`: `linkLibs.rsp` keeps forward slashes (gcc reads response files
  with backslash escapes); global-target arguments quote on Windows
  (`escapeForShellOldStyle`).
- `dc9b3173`: `ConvertToQuotedOutputPath` uses backslashes on Windows unless
  the generator forces Unix paths (NMake/JOM object lists); static libraries
  built with archiving rules always use a link script (MSYS Makefiles); Ninja
  custom command programs use the Windows shell form on Windows hosts.

## To verify next time the VM runs

Re-run `scripts/windows/altbuild.ps1 -Sync` (MinGW, MSYS, NMake JOM, NMake,
Ninja) and `scripts/windows/vslegacy.ps1` (Visual Studio 2022, 2019, 2017,
2015) at the current commit. Both expect the VM layout described in their
headers (`C:\src\cmake-rust`, `C:\cmake-4.1.0`, Build Tools under
`C:\BuildTools*`, MSYS2 at `C:\msys64`, jom at `C:\jom`).
