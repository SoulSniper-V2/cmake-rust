# RunCMake conformance

The scoreboard measures a staged `cmake-rust` executable against Kitware's
unmodified RunCMake drivers on Linux x86-64 with Ninja. The reference is a clean
Kitware CMake 4.1.0 checkout at `2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1` and
a Ninja build directory configured with `BUILD_TESTING=ON`. Use a reference
build with its test helper executables built for the broadest host coverage.

## Run the harness

Requirements include Python 3.11+, Ninja, the native compiler tools used to
configure the reference build, and strace with `--kill-on-exit`. The runner
prefers Kitware `ctest` and `cpack` beside the oracle executable, falls back
to host executables, and records their versions. Use `--ctest` and `--cpack`
to select them explicitly. Kitware CTest supplies the inventory and can run
tests for mixed suites that use it as a helper.

```sh
kitware=/path/to/kitware
oracle_build=/path/to/kitware-build
evidence=/path/to/conformance-evidence

KITWARE_SOURCE="$kitware" scripts/conformance/stage-candidate.sh \
  /path/to/rust-cmake "$evidence/staged-candidate"

scripts/conformance/run.py --kitware "$kitware" --oracle-build "$oracle_build" \
  --candidate "$evidence/staged-candidate/bin/cmake" \
  --out "$evidence/baseline" --oracle-cache "$evidence/oracle-cache" \
  --official --repeat 2
```

Staging copies the executable and links `share/cmake-4.1/Modules` and
`share/cmake-4.1/Templates` to the pinned checkout. Use fresh directories for
the stage and for each scored run. The default paths for `--kitware` and
`--oracle-build` point at the supplied validation trees under
`/tmp/cmake-rust-validation.hSLgEZHR`. The runner does not build Rust or CMake.

Omit `--official` for development. A development run defaults to one
repetition and accepts repeatable exact suite selectors such as
`--suite RunCMake.CommandLine`. There is no per-case selector. Use
`--no-audit` to avoid strace overhead in development. All runs use up to six
suite workers by default and set `CMAKE_BUILD_PARALLEL_LEVEL=2`; change the
worker count with `-j`. The default timeout is 240 seconds for each
suite, executable, and repetition. Set it with `--timeout`.

`--primary-generator "Ninja Multi-Config"` rewrites the registered lane's
`RunCMake_GENERATOR` and `RunCMake_GENERATOR_IS_MULTI_CONFIG` values for both
oracle and candidate. This is the multi-config counterpart of the registered
Ninja lane; cases explicitly selecting a third generator remain in the
other-generator bucket unless scored with `--score-generator`.
`--swift-compiler /path/to/swiftc` places that compiler's directory first in
the identical oracle/candidate `PATH` and fills registered empty
`-DCMake_TEST_Swift=` and `-DCMAKE_Swift_COMPILER_VERSION=` suite options.
Without the option those upstream registrations retain the reference build's
empty values and skip their Swift cases exactly as recorded.
`--cxx-modules-compiler /path/to/clang++` does the same for C++ module
compilation: the compiler's directory goes first in `PATH`, it becomes `CXX`
(and its sibling `clang` becomes `CC`), and the registered empty
`-DCMake_TEST_MODULE_COMPILATION=` option gets `--cxx-modules-features`
(default: upstream's Linux clang CI list without `import_std23`, which needs
libc++ modules). `clang-scan-deps` must sit beside the compiler. The
compiler's and scanner's SHA-256, version and the feature list are recorded in
the evidence context and join the oracle cache key only when the option is
used.

`--oracle-cache` reuses oracle logs by suite and repetition. Its key covers the
oracle SHA-256, checkout, build configuration, available registered helpers,
inventory, harness and baseline hashes, tool versions and hashes, host, audit
configuration, and timeout. Cached logs are copied into the new evidence
directory with the original commands and environment. Use a fresh cache after
changes to host dependencies beyond those recorded in the key.

To check the harness itself, stage a separate copy of `$oracle_build/bin/cmake`
and run with `--self-test`, supplying the staged copy as `--candidate`. The
runner checks that its bytes match the oracle and labels the result as a
harness self-test. Select about ten suites to keep this calibration quick.

```sh
scripts/conformance/run.py --compare \
  "$evidence/baseline/report.json" "$evidence/next/report.json"
```

Comparison uses suite name, upstream case label, and occurrence index. It lists
pass-to-nonpass regressions and newly passing cases common to both
denominators, with a separate count of additions and removals in coverage.

## What counts

- The inventory comes from `ctest --show-only=json-v1`. Every registered
  `RunCMake.*` suite is listed. Upstream CTest registration already applies
  build-time platform and dependency conditions.
- Each in-scope registration runs the upstream driver using the oracle's
  `cmake -P` and sets `CMAKE_COMMAND` to the executable under test. Each
  side and repetition has a temporary build tree, home, and temp directory.
  The runner preserves paths relative to the registered build tree and leaves
  `RunCMake_TEST_FILTER` unset.
- A case is an upstream `PASSED` or `FAILED` result announcement, including
  its variant description. The driver trace identifies announcements from the
  RunCMake implementation and its test helpers, and captures case output.
  Repeated labels are indexed in emission order. Upstream checks which emit
  no case verdict appear in suite-level results and logs.
- A scored case passed on the oracle in every repetition under the lane's
  generator scope. A candidate pass requires matching upstream verdicts
  across repetitions and, for audited runs, a valid execution audit. Missing
  results, failed checks, candidate nondeterminism, and unverifiable candidate
  execution count against the score. Repetition checks compare verdicts and
  presence. A change in text that leaves the verdict unchanged does not
  change the score.
- strace records subprocess execs. The candidate suite must execute the
  staged binary and must not successfully execute another CMake beyond
  the one exact oracle driver invocation. The audit recognizes canonical
  paths and CMake executable names. Unparsed successful exec records
  invalidate the audit. It is a suite-level process provenance check.

## Coverage buckets

| Bucket | Why it is separate |
| --- | --- |
| Out-of-scope standalone tool | `CPack*`, `CTest*`, `ctest_*`, GUI suites, `WorkingDirectory`, and the CPack/CTest preset suites primarily exercise separate executables. The report lists each excluded registration and its justification. In mixed suites, direct standalone scripts invoked through `RunCTest.cmake` and CTest's `--build-and-test` command are counted separately. CTest checks on artifacts generated by the candidate remain in scope. |
| Other generator | The registered driver starts with `-G Ninja`. The oracle driver's generator overrides and explicit requests for other known generators are recorded separately, including commands in audited subprocess traces. Builds reusing a recorded case working directory inherit its generator scope. Unregistered platform and generator branches stay outside the inventory. |
| Oracle failure | Oracle failures, timeouts, audit issues, missing helpers, and suites with no emitted case verdicts are exposed separately. In a partially failing suite, cases that consistently pass the oracle still count. Oracle nondeterminism is recorded separately at the case level and excluded from the denominator. |
| Unexpected case or unselected suite | Candidate-only verdicts have no reference result. In a development subset, other registered suites remain visible as unselected. |

The JSON report includes hashes, versions, workspace Git HEAD, original CTest
inventory, run commands and environments, per-case observations, and normalized
diagnostic counts. `scoreboard.md` gives the overall and per-suite pass rates
and the 25 most frequent failure reasons. See `logs/<suite>/<side>-<repetition>/`
for the driver streams, execution trace, and case logs. The histogram uses the
first substantive candidate diagnostic when available and falls back to the
upstream assertion or the outcome recorded by the harness. Paths, timings, and
addresses are normalized in the histogram. Candidate failures are data and
still produce a successful harness exit after the evidence is written.

## Reviewed Linux Ninja case baseline

The [case ledger](../compatibility/linux-ninja-cases.json) pins the case
names and occurrence numbers from the two-pass audited run at
`efec1d55b9a6b83fc2da1ffb0b143ce840f9d472`. Both tools passed all
5,866 scored cases twice. Of 336 registered suites, 275 passed, 60
covered standalone tools and the Swift driver returned without a verdict
because its registered compiler option was empty. The report labels that
suite `oracle_failure`. Eight individual CTest cases in mixed suites are
also excluded. No scored case varied between repetitions. These results
cover the cmake executable only.

Run `scripts/conformance/verify-ledger.sh` from the repository root with
`CMAKE_RUST_VALIDATION` set to build, stage, audit and compare in one step.

Use the official command above with these additional arguments to reproduce
the reviewed scope. Run the checker against the resulting report.

```sh
scripts/conformance/run.py --kitware "$kitware" --oracle-build "$oracle_build" \
  --candidate "$evidence/staged-candidate/bin/cmake" --out "$evidence/repeated" \
  --official --repeat 2 -j 2 --timeout 420 --score-generator 'Ninja Multi-Config' \
  --score-generator 'CodeBlocks - Ninja' --score-generator 'CodeLite - Ninja' \
  --score-generator 'Eclipse CDT4 - Ninja' --score-generator 'Kate - Ninja' \
  --score-generator 'Sublime Text 2 - Ninja'
scripts/conformance/check-ledger.py "$evidence/repeated/report.json"
```

The checker rejects missing cases, failed audits, changed verdicts and changes
to the generator or exclusion inventory. For intentional changes use
`--snapshot NEW_FILE` and review the diff before replacing the baseline.
Keep raw logs and the original report alongside its recorded SHA-256.

## Linux integration builds

With the two clean pinned checkouts and built oracle under
`$CMAKE_RUST_VALIDATION/{llvm-project,kitware,kitware-reference}`, run
`cargo build --release --locked --bin cmake` and then
`JOBS=4 scripts/verify-linux-builds.sh`. Use `--configure-only` to stop
after comparing generated files, target inventories, compile databases
and Ninja command lines including link commands. Build traces and logs
remain in the printed directory under `target/`. The full run exercises
Clang with lit and the newly built CMake with pinned Kitware CTest.

At the ledger revision the two staged installations matched on 619 LLVM
and 343 Kitware files with the existing tree normalizations. Ninja listed
26,353 LLVM outputs and 2,600 Kitware outputs. The compile databases held
4,171 and 1,139 entries respectively. The normalized command sequences
for `check-clang` and Kitware `all` matched including ordering. An earlier
comparison at `9141835c` using the oracle directly from its build tree
differed in Kitware's configure log and regeneration dependencies because
the oracle read modules inside the project tree. Staging both executables
with the same distribution layout removed those differences.

Use `--with-reference` for independent builds of both generated trees.
This additionally compares lit totals, ordered CTest names and CTest counts,
and requires Ninja to report no work on a second build for each side.

The supplemental two-repetition runs with the same candidate binary and
explicit compilers scored 273/273 C++ module cases on Ninja and 278/278
on Multi-Config (three cases selecting Ninja were excluded in the latter).
Swift 6.4.3 scored 26/26 and 29/29 respectively. One additional case,
`IncrementalSwift-second`, passed then failed on the oracle and failed then
passed on the candidate under Ninja. Under Multi-Config it failed twice on
both sides. These supplemental cases are separate from the official count.

### Paired run at `b4e19163`

On Linux x86-64 with GCC 13.3.0, Ninja 1.11.1, Release and four jobs,
the [paired build record](../compatibility/linux-paired-build.json) identifies
the same candidate binary as the audited case ledger. Both source checkouts
were clean before and after the run. All five candidate execution traces
(two configurations, Clang, check-clang and Kitware build) recorded only the
Rust executable as cmake. CTest subsequently exercises the newly built
Kitware programs by design.

| Measurement | LLVM with Clang 20.1.8 | Kitware CMake 4.1.0 |
| --- | ---: | ---: |
| Matching normalized generated files | 619 / 619 | 343 / 343 |
| Matching Ninja output entries | 26,357 | 2,600 |
| Matching compile database entries | 4,171 | 1,139 |
| Matching Ninja command lines | 3,808 | 1,198 |
| Second build on each side | No work | No work |

Both Clang builds discovered 46,315 tests, with 42,430 passes, 29 expected
failures, 3,846 unsupported, 10 skipped and zero unexpected failures. This
comparison checks lit counts. Both Kitware builds passed all 684 tests with
the same ordered test names. All four additional LLVM output entries versus
the earlier configure-only run belong to `check-clang-analysis-__pycache__`.
A prior lit run had left an ignored Python bytecode directory visible to
LLVM's directory scan. Both generators included it and no output was removed
from the comparison.

The same binaries passed `scripts/verify-zlib.sh` at the pinned zlib 1.3.1
commit with 34 normalized compile commands, two passing tests, eight matching
install entries, identical exported symbol sets, four gzip pairings on a
1,048,979-byte input and no-op rebuilds.

### Tracing LLVM compiler flags

Run `scripts/verify-llvm-explain.sh` with the same validation directory
and a release build. It checks the provenance of a directory definition,
a transitive option and a transitive include path, then builds a C++ object.
For an existing LLVM 20.1.8 tree configured with the Rust executable, try

```sh
target/release/cmake -S "$CMAKE_RUST_VALIDATION/llvm-project/llvm" -B "$build" \
  --explain SupportTests -Wno-suggest-override
```

The chain `SupportTests -> llvm_gtest_main -> llvm_gtest` leads to
`third-party/unittest/CMakeLists.txt:70`, where `set_target_properties`
sets the interface option. Line 77 introduces the GoogleTest include
directory through the same chain. The query runs during configuration.
An unknown target or untracked flag returns a nonzero exit after generation
finishes. The compiler test also checks that a failed query leaves the
Ninja build usable.

### Verifying later builds against the paired run

The [follow-up at 6cccd852](../compatibility/linux-build-416916db.json)
used a fresh oracle configuration for each graph and the retained paired
run for test comparisons. Its candidate passed all 684 CTest cases and
matched the Clang totals above. The five traces contained 435 cmake
invocations, all at the staged Rust path. Both rebuilds had no work.

To check a completed Linux gate, supply the workspace printed by the runner
and the expected executable SHA-256 from the independently tested artifact.

```sh
python3 scripts/conformance/check-linux-build.py "$workspace" --candidate-sha256 "$sha256"
```

The checker compares the recorded graph hashes within each candidate and
oracle pair and checks entry counts against the baseline. It also checks
the ordered CTest inventory digest, each test number and name in the pass
lines, aggregate lit results, no-op rebuild logs and traced cmake paths.
The JSON output records raw evidence hashes. The lit log does not identify
each passing test, so this cannot establish per-test Clang agreement.

### Linux archive verification

The [package record](../compatibility/linux-package.json) covers the Linux
x86-64 archive tested at `b55fe4e7`. The extracted executable matched the
SHA-256 of the two-pass audited executable. All 5,866 eligible cases passed
twice with the reviewed exclusions. The 958 Rust tests, 1,462 differential
scripts and 647 CLI cases passed. The CLI comparison passed again with
both installations under paths containing spaces and each using its own
module directory. This includes three closed-pipe comparisons that check
Unix process termination and stderr.

The test archive contains no symlinks and only cmake under bin. The
relocation check verified its data against the pinned Git tree and ran the
compiler provenance and zlib checks. A separate experiment placing the
zlib **sources** under a path with spaces caused a redundant relink on
both sides. Ninja reported the split zlib.map dependency. This remains
a shared limitation of that build setup.

### Native Linux generator comparisons

With `CMAKE_RUST_VALIDATION` set as above and the Unix Makefiles reference
at `$CMAKE_RUST_VALIDATION/kitware-reference-make2`, run

```sh
JOBS=2 scripts/conformance/build-multi-reference.sh
JOBS=2 scripts/conformance/verify-generators.sh
```

The first command builds pinned Kitware in Release using Ninja Multi-Config
and saves the native CTest inventory. The second stages one Rust executable
for both comparisons and runs two audited repetitions per generator. The
Makefiles comparison uses a byte-identical copy of reference CTest beside
the candidate so its build rules invoke Rust. Standalone CTest cases remain
excluded. Make controls nested parallelism through its jobserver.

The native Multi-Config registration had 336 RunCMake suites. Relative to
the 336 single-config Ninja registrations it added `LinkWarningAsError`
and omitted `ExtraGenerators`. Overriding the primary generator on a
single-config inventory misses this difference. Earlier mixed-generator
results and targeted runs using that override are separate evidence.
