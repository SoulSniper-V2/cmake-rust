# Windows status

Measured on a local Windows Server 2025 VM (x86_64) against the official
Kitware CMake 4.1.0 Windows release (`C:\cmake-4.1.0`). The Windows oracle SHA-256 is
`de9a9266f8065aaac2bc0ed0a12d1114fbfcb6945fed8f1ba897291786c32ba6`.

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

The harness reports a successful case only when every requested command
exits zero. A matching nonzero exit is counted separately. A zero CTest
exit can include projects that register no tests. The harness compares
CTest output, but does not require matching compiler or configure diagnostics.

At `567a435b378dd002e80dd422b82da518d0e9ade2` the candidate SHA-256 was
`0e3d25054b1e9a36bd8c9f56ee9ce82d0360e94c77589297d01930f9c1448278`.

| Generator | Matched / attempted | Successful | Matched nonzero |
| --- | ---: | ---: | ---: |
| Visual Studio 17 2022 | 13 / 13 | 8 | 5 |
| Visual Studio 16 2019 | 13 / 13 | 2 | 11 |
| Visual Studio 15 2017 | 13 / 13 | 0 | 13 |
| Visual Studio 14 2015 | 13 / 13 | 0 | 13 |
| MinGW Makefiles | 10 / 10 | 7 | 3 |
| MSYS Makefiles | 10 / 10 | 7 | 3 |
| NMake Makefiles | 10 / 10 | 5 | 5 |
| NMake Makefiles JOM | 9 / 10 | 5 | 4 |
| Ninja | 10 / 10 | 5 | 5 |

At `1713c2576a6b92600430ff19ee891217f7e9803a` the same executable ran
three additional Windows DLL and export projects on each non-VS generator.
63 of 65 comparisons matched. MSYS used a quoted backslash path for
`lib.def`. Serial JOM removed the previous difference in progress files
after parallel build failures on `targets/object_files`, but showed a
different order of the two prerequisites for `cond.dir\all`. Kitware's
`Source/cmTargetDepend.h` orders by pointer address. Starting at `2a5fc6b1`,
the harness reports order-only differences and sorts consecutive prerequisite
lines with the same left-hand side ending in `all` or `codegen` in
`CMakeFiles/Makefile2`. It retains duplicate dependencies and recipe order.

The rerun at `2a5fc6b10e9bdd287f8795788da3fa043cab6050` used candidate
SHA-256 `efc7efbd0b5f0a1c72eff1d13ddfe8413102b17040cd3d0e57abec0d1afca3ac`.
All 65 comparisons matched without any order-only differences. The raw
exit logs show 44 successful cases, five configure failures and 16 build
failures shared by both sides.

| Generator | Matched / attempted | Successful | Matched nonzero |
| --- | ---: | ---: | ---: |
| MinGW Makefiles | 13 / 13 | 10 | 3 |
| MSYS Makefiles | 13 / 13 | 10 | 3 |
| NMake Makefiles JOM | 13 / 13 | 8 | 5 |
| NMake Makefiles | 13 / 13 | 8 | 5 |
| Ninja | 13 / 13 | 8 | 5 |

The shared failures are `install/subdir_dest` at configure time,
`makefiles/custom_command_program_relative` and `targets/object_files`
at build time, plus `makefiles/subdir_shared_codemodel` and `install/dll`
with MSVC. The cases include a shell script, Unix object paths and DLLs
without the import libraries the Windows linker requests. All three
added Windows export projects built with all five generators.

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

## Reproduction

Re-run `scripts/windows/altbuild.ps1 -Sync` (MinGW, MSYS, NMake JOM, NMake,
Ninja) and `scripts/windows/vslegacy.ps1` (Visual Studio 2022, 2019, 2017,
2015) at the current commit. Both expect the VM layout described in their
headers (`C:\src\cmake-rust`, `C:\cmake-4.1.0`, Build Tools under
`C:\BuildTools*`, MSYS2 at `C:\msys64`, jom at `C:\jom`).
