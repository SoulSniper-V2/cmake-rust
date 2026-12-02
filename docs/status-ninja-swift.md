# Ninja Swift support status

Status: complete for the scoped Ninja and Ninja Multi-Config Swift gap.

Implemented:

- Split Swift module compilation for Ninja and Ninja Multi-Config, including
  target-wide module edges, output-file-map generation, swiftmodule outputs,
  compile modes, response files, compile commands, linked-target module
  dependencies, and Swift module-directory include propagation.
- CMP0157 OLD one-step Swift compile/link generation and CMP0157 NEW split
  compilation.
- CMP0195 module-triple paths, `Swift_MODULE_NAME`,
  `Swift_MODULE_DIRECTORY`, `Swift_DEPENDENCIES_FILE`, and
  `Swift_DIAGNOSTICS_FILE` handling.
- File-API codemodel entries for linked-target Swift module include
  directories, including their link-item backtraces.
- The Ninja multi-`CMAKE_OSX_ARCHITECTURES` Swift rejection.
- `scripts/conformance/run.py` can rewrite the registered RunCMake lane with
  `--primary-generator` and enable registered Swift suite options with
  `--swift-compiler`.
- `scripts/projdiff.py` has `requires-swift.txt` case skipping and a
  `--swift-compiler` option.
- Unix Makefiles rejects Swift with the same
  `Swift language not supported by "Unix Makefiles" generator` diagnostic as
  the oracle.

Final evidence on the implementation at `c9ae92f` plus documentation-only
README/status edits:

- Targeted Swift projdiff cases: 12/12 passed with Swift 6.4.3
  (`/tmp/final-projdiff-swift.log`). The cases cover executables, static and
  shared libraries, mixed C+Swift, module name/directory control, CMP0157
  OLD/NEW, compilation modes including single-output wholemodule mode,
  output-file-map customization, install/export, file-API output, and the
  Unix Makefiles unsupported diagnostic.
- Full projdiff, Ninja lane: 551/551 passed, 12 skipped without a Swift
  compiler (`/tmp/final-projdiff-ninja.log`).
- Full projdiff, Unix Makefiles lane: 551/551 passed, 12 skipped without a
  Swift compiler (`/tmp/final-projdiff-umf.log`).
- RunCMake.Swift, Ninja lane: 27/27 passed (`/tmp/swift-rc-ninja2`), and the
  two-repetition audited run also passed 27/27
  (`/tmp/swift-rc-ninja-r2`).
- RunCMake.Swift, Ninja Multi-Config lane: 30/30 passed
  (`/tmp/swift-rc-nmc2` and `/tmp/swift-rc-nmc-final`).
- Other Swift-mentioning RunCMake suites: 44/44 passed on the final
  candidate (`/tmp/swift-rc-related-final`): CompileWarningAsError 21/21,
  CheckCompilerFlag 8/8, CheckSourceCompiles 9/9, LinkerSelection 6/6.
- Final standard gates: cargo build/fmt/clippy/test chain exit 0 (956 Rust
  tests passed), difftest 1459/1459, clitest 644/644.

Known upstream nondeterminism, not a remaining cmake-rust gap:

- Upstream orders multiple linked Swift module dependencies by
  `cmGeneratorTarget` pointer value through `cmTargetDependSet`. In ten fresh
  oracle configures of a two-module probe, the oracle emitted `A.swiftmodule
  B.swiftmodule` three times and `B.swiftmodule A.swiftmodule` seven times;
  the candidate deterministically emits the former. This is upstream run-to-run
  nondeterminism, not a semantic ordering requirement.
- The upstream `IncrementalSwift-second` test depends on Swift 6.4.3's
  incremental-driver invalidation timing. A controlled binary-dir reproduction
  run against oracle and candidate produced the same sequence of outcomes in
  both implementations: seven compile failures, then one link failure, then
  two successful-but-stale rebuilds (`/tmp/incbin-stress-oracle.log` and
  `/tmp/incbin-stress-cand.log`). Consequently single conformance repetitions
  can occasionally report the link failure or stale success even though the
  generated Ninja graphs match the oracle. This was observed as 26/27 in two additional single-config repetitions
  (`/tmp/swift-rc-ninja-final` and `/tmp/swift-rc-ninja-final2`) and as a
  candidate repeat-status change in `/tmp/swift-rc-nmc-r2`; the clean Ninja and Multi-Config passes above are
  the positive evidence. Making the candidate force recompilation would
  diverge from the oracle, so it is intentionally not done.

Remaining scoped gaps: none.

## Integration on main (2026-12-01)

Re-measured after rebasing onto main with Swift 6.4.3: projdiff 573/573 with
`--swift-compiler` (561 + 12 Swift cases), RunCMake.Swift 26/26 Ninja
(`conformance/swift-u3`) and 29/29 Ninja Multi-Config (`swiftnmc-u3`).  The
oracle failed one case in each lane (the nondeterministic
`IncrementalSwift-second`), which the harness excludes rather than scores.
Re-measured on `427b1c4` (`swift-rw13` 26/26, `swiftnmc-rw13` 30/30: the
oracle passed `IncrementalSwift-second` this time, so it was scored); older
evidence trees have been pruned.
