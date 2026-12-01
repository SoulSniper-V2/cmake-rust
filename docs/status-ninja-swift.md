# Ninja Swift support status

Implemented so far:

- Split Swift module compilation for Ninja and Ninja Multi-Config, including
  target-wide module edges, output-file-map generation, swiftmodule outputs,
  compile modes, response files, compile commands, linked-target module
  dependencies, and Swift module-directory include propagation.
- CMP0157 OLD one-step Swift compile/link generation.
- CMP0195 module-triple paths, `Swift_MODULE_NAME`,
  `Swift_MODULE_DIRECTORY`, `Swift_DEPENDENCIES_FILE`, and
  `Swift_DIAGNOSTICS_FILE` handling.
- The Ninja multi-`CMAKE_OSX_ARCHITECTURES` Swift rejection.
- `scripts/conformance/run.py` can now rewrite the registered RunCMake lane
  with `--primary-generator` and enable registered Swift suite options with
  `--swift-compiler`.
- `scripts/projdiff.py` has `requires-swift.txt` case skipping and a
  `--swift-compiler` option.

Current evidence:

- `scripts/projdiff.py -j 6 --swift-compiler /tmp/cmake-rust-validation.hSLgEZHR/toolchains/swift/usr/bin/swiftc` on the nine new
  `tests/projects/languages/swift_*` cases: 9/9 passed.
- RunCMake.Swift, Ninja lane, audited, one repetition: 27/27 cases passed
  (`/tmp/swift-rc-ninja2`).
- RunCMake.Swift, Ninja Multi-Config lane, audited, one repetition: 30/30
  cases passed (`/tmp/swift-rc-nmc2`). An earlier Multi-Config run had one
  incremental-compilation mismatch; a clean manual reproduction of that
  scenario produced the expected compile failure in both oracle and
  candidate, and the repeated suite passed. This needs repeat-stability
  evidence before the gap is called closed.
- Related audited Ninja-lane suites with registered Swift options:
  CompileWarningAsError 21/21, CheckCompilerFlag 8/8,
  CheckSourceCompiles 9/9, LinkerSelection 4/6
  (`/tmp/swift-rc-related`). The two LinkerSelection failures are the
  pre-existing `$<LINK_LANGUAGE:...>`/LINKER_TYPE context rejection in
  CustomLinkerType, not a Swift generation mismatch.
- The Swift projdiff set is now 12/12 with the toolchain, including
  output-file-map customization and single-output wholemodule mode.
- `swift_fileapi` projdiff case: 1/1 passed, including the codemodel
  backtrace of linked-target Swift module include directories.
- `swift_unix_makefiles_unsupported` projdiff case: 1/1 passed; both sides
  emit the upstream `Swift language not supported by "Unix Makefiles"
  generator` error.

Remaining validation:

- Finish repeat-stability and final full-gate evidence on the last commit.
- Decide whether the README known-gap entry can be removed only after the
  full evidence above is stable.
