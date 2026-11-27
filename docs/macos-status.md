# macOS parity status

The validation host is the arm64 Namespace devbox `exhibit-mac`, running macOS
27.2 and Xcode 27.0 (27A266a). The oracle is Kitware CMake 4.1.0 at
`2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1`.

| Candidate | Build | difftest | clitest | projdiff | RunCMake (Ninja) |
|---|---|---:|---:|---:|---:|
| `843b9f8174e8` | Failed | Blocked | Blocked | Blocked | Blocked |
| `f6b84658dbde7` | Passed | 1263/1283 | 514/538 | 47/178 | Unscored |
| Darwin libraries and XCFramework slices | Passed | 1269/1283 | 526/538 | Running | Running |

The initial candidate had five compile errors across four files. Darwin
does not expose Linux's `pipe2` or `__errno_location`, and its `mode_t`
is narrower than the Linux type. The Ninja oracle built with tests enabled.

The first runnable baseline uses Rust's POSIX pipe and permissions APIs and
Darwin's errno accessor. Its project comparisons include differences caused
by the checkout's two absolute path spellings. Both RunCMake lanes produced
upstream verdicts, but the same path mismatch hid them from the trace filter.
The validated harness recognizes both spellings.

The Xcode oracle was configured with the Xcode generator and built with
`xcodebuild` in Release. On the first runnable candidate, Xcode tree
comparison passed 0/3 projects (`basic/none`, `basic/c_libs`, and
`platform/darwin_app`). The candidate could not configure any of them.

The XCFramework smoke project links an arm64 slice directly and through an
imported target. Both consumers include the headers from the selected slice
and pass CTest on Ninja, Ninja Multi-Config, and Unix Makefiles (6/6 tests).
The restored devbox uses a workspace-local Ninja 1.13.1 because its original
Homebrew Ninja did not survive suspension. Scores from the resumed run
before restoring Ninja do not measure successful Ninja configurations.

Set `CMAKE_RUST_VALIDATION` to the directory containing the pinned
`kitware` checkout and `kitware-reference` build. Set
`CMAKE_RUST_TEST_PATH` to include the host's Ninja binary, such as
`/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin` on the validation host.
Stage the release binary with `scripts/stage-prefix.sh` and pass the staged
`bin/cmake` to the harnesses with `--candidate`.

The Mac RunCMake development lane uses `--no-audit` because the execution
audit relies on Linux `strace`. For an Xcode-configured oracle build, use
`--oracle-build` with that build directory and `--score-generator Xcode`.
The default Xcode oracle configuration is Release (`--build-config`).

Linux gates passed for the portability change. The counts were 941/941 Rust
tests, 1283/1283 difftest, 538/538 clitest, and 178/178 projdiff. Formatting
and release Clippy with warnings denied also passed.
