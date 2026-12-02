# Extra generators status

CodeBlocks, CodeLite, Eclipse CDT4, Kate and Sublime Text 2 wrap the Ninja
and Unix Makefiles generators.  Evidence below was measured on `df1e01d`
against the pinned oracle (Kitware CMake 4.1.0, `kitware-reference`).

## Project differentials

`scripts/projdiff.py` over every project case (606 cases, 12 skipped for
missing toolchains) passes in full for each generator:

| generator | result |
| --- | --- |
| CodeBlocks - Ninja | 605/605 (before `extra/eclipse_msvc_envvar`) |
| CodeLite - Unix Makefiles | 605/605 (before `extra/eclipse_msvc_envvar`) |
| Kate - Ninja, Kate - Unix Makefiles | 605/605 each (before `extra/eclipse_msvc_envvar`) |
| Sublime Text 2 - Unix Makefiles | 605/605 (before `extra/eclipse_msvc_envvar`) |
| Eclipse CDT4 - Ninja, Eclipse CDT4 - Unix Makefiles | 606/606 each |

The RunCMake lanes score the extra generators as additional generators
(re-measured on `ceb06bad`: `full-rw14` 6287/6287, `make-rw14` 5567/5567).

## Fuzzing and real projects

- `scripts/fuzz_project.py --cxx --build-types`, 40 cases per generator
  (seeds 12100-12500) for Kate - Ninja, Sublime Text 2 - Unix Makefiles,
  Eclipse CDT4 - Ninja, CodeLite - Ninja and CodeBlocks - Unix Makefiles:
  0 failures.
- `scripts/treediff.py` configure trees of the corpus under
  `/tmp/cmake-corpus-sweep/src`: fmt, pugixml, brotli, libpng, glfw and
  nlohmann-json with Kate - Ninja, Eclipse CDT4 - Ninja and CodeBlocks - Unix
  Makefiles; lz4, libuv, Catch2, SDL, curl and libjpeg-turbo with Kate - Ninja
  and Eclipse CDT4 - Ninja: 0 differing files.  cJSON and re2 fail to
  configure identically on both sides (exit 1).

## Behaviors covered by fixtures

- Target order is `cmLocalGenerator::GetGeneratorTargets`: configured
  targets, the GLOBAL_TARGET copies, then targets added during generation;
  imported targets are excluded (`extra/*_generated_targets`).
- Kate's file list resolves every non-generated source file through
  `cmSourceFile::ResolveFullPath`, including its "Cannot find source file"
  error (`extra/kate_source_resolution`).
- Sublime Text computes each source's flags, defines and includes for both
  the target and its `/fast` rule; the values are not written but their
  diagnostics are (`extra/sublime_source_property_genex_errors`).
- Eclipse stores `CMAKE_ECLIPSE_ENVVAR_<name>` cache entries for MSVC
  environments and saves the cache at generate time
  (`extra/eclipse_msvc_envvar`).

## Not covered

The Windows-only host combinations (MinGW Makefiles, NMake Makefiles) are
not available on this Linux host.
