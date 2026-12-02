# Watcom WMake status

## Done

- Activated `Watcom WMake` as a non-Windows Makefile-generator flavor, matching Kitware's generator registration.
- Ported the upstream `cmGlobalWatcomWMakeGenerator` flavor state: `!include`, `&` continuations, `-h` recursive silence, `@%null` empty rules, `.ERASE`, `.SYMBOLIC` rule marking, non-Unix `cd` behavior, no GNU jobserver `+` prefixes, and no parallel-build forwarding.
- Ported Watcom language setup, including `WATCOM=1`, quoted include paths, mangled object names, `.SYMBOLIC`, and `wcl` for `CMAKE_SYSTEM_PROCESSOR=I86` / `wcl386` otherwise.
- Ported Watcom shell and response-file quoting (`CMAKE_<LANG>_USE_WATCOM_QUOTE`), object-list formatting, library-list response files, and versioned import-library naming.
- Ported Watcom compile-definition rendering and the `AppendFlags` escaped-quote special case.
- Matched upstream captured-build handling of Open Watcom W1008 missing-library diagnostics in `try_compile` builds. A normal `cmake --build` is passthrough output, and the oracle likewise does not promote that warning to a failing exit status there.
- Extended `scripts/projdiff.py` with the real Open Watcom environment and WMake's directory/build invocation. Watcom cases skip cleanly when the toolchain is unavailable.
- Extended `scripts/conformance/run.py` with a faithful `--run-generator` lane that rewrites the registered RunCMake generator and make program for oracle and candidate alike, injects the Open Watcom environment for both sides, and includes the lane in the oracle-cache key.

## Evidence

All commands used the pinned Kitware CMake 4.1.0 oracle and Open Watcom v2 at `/tmp/cmake-rust-validation.hSLgEZHR/toolchains/openwatcom`.

- Project differential, real WMake configure/build lane: **14/14 passed** (`/tmp/projdiff-watcom-final2.log`).
  - Existing coverage: `tests/projects/basic/c_libs`, Makefile custom-command/install/dependency cases, `tests/projects/targets/custom`, and `tests/projects/targets/object_files`.
  - New Watcom fixtures: `compile_definitions`, `quoting_special_chars`, `response_files`, and `subdirs_install`.
- RunCMake Watcom lane against the Unix-Makefiles oracle inventory: **262/262 scored cases passed in 7/7 suites** (`/tmp/rcmake-watcom-final2`):
  `RunCMake.Make` 7 pass / 7 oracle-failure exclusions, `BuildDepends` 16/18, `add_custom_command` 24/4, `add_custom_target` 11/2, `install` 168/15, `ObjectLibrary` 33/10, and `TargetObjects` 3/1. The second number is cases the oracle itself did not pass under Watcom; the conformance harness excludes them rather than counting them as candidate failures.
- Final gates (`/tmp/watcom-gates-final2.log`) all passed:
  `cargo build --release --locked`, `cargo fmt --check`, `cargo clippy --release --locked --all-targets -- -D warnings`, `cargo test --release --locked` (**956/956**), `scripts/difftest.py -j 6` (**644/644**), `scripts/clitest.py -j 6` (**1459/1459**), `scripts/projdiff.py -j 6` (**555/555**), and `scripts/projdiff.py -j 6 --generator "Unix Makefiles"` (**555/555**).

## Notes and remaining limits

- The new fixtures intentionally include one oracle-faithful negative build case: WMake cannot represent some makefile target names containing spaces. The candidate reproduces the oracle's generated files and the resulting WMake failure rather than inventing a different behavior.
- No Windows-host Watcom behavior was added beyond the existing flavor abstractions; this branch's evidence is for the Linux host required by the task.
- No full 333-suite RunCMake run was performed; the measured lane covers the Makefile-generation suites relevant to this change.

## Integration on main (2026-12-01)

Rebased onto main with the Swift and DEPRECATION-frequency work and
re-measured with the pinned oracle: Watcom WMake projdiff 14/14, RunCMake
Watcom lane 262/262 in the same 7 suites (`conformance/watcom-u3`), and the
standard lanes 6287/6287 Ninja (`full-u3`) and 5567/5567 Unix Makefiles
(`make-u3`).  The same counts were re-measured on `59a2e538` (`watcom-rw15`,
`full-rw15`, `make-rw15`); older evidence trees have been pruned.
