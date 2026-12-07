# macOS parity status

The validation host is the arm64 Namespace devbox `exhibit-mac`, running macOS
27.2 and Xcode 27.0 (27A266a). The oracle is Kitware CMake 4.1.0 at
`2a2c2e0b2658f7c07e00fcf649882fd5578c2fc1`.

| Candidate | Build | difftest | clitest | projdiff | RunCMake (Ninja) |
|---|---|---:|---:|---:|---:|
| `843b9f8174e8` | Failed | Blocked | Blocked | Blocked | Blocked |
| `f6b84658dbde7` | Passed | 1263/1283 | 514/538 | 47/178 | Unscored |
| `cdee797` | Passed | 1269/1283 | 526/538 | 109/178 | 5774/5845 |
| `ef2d2a7` | Passed | — | — | — | 5788/5845 |
| `c969124` | Passed | 1269/1283 | 525/538 | 109/178 | — |
| `98e80b9` | Passed | — | 534/538 | — | 5797/5845 |
| `c021628` | Passed | 1269/1283 | 534/538 | 109/178 | — |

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
The restored Ninja RunCMake report counted 71 candidate failures and excluded
102 cases for which the oracle did not establish a passing verdict. Gaps
include Apple text stubs, Mach-O runtime dependency collection, Swift
compilation and host libarchive's Zstandard support.

The initial Rust Xcode port (`bb2977e`) writes the OpenStep project graph,
caches target and project IDs, sets per-configuration settings, and writes
shared schemes, workspace preferences and the regeneration makefile. It uses
the installed `xcodebuild` for compiler probes and builds. A single-target
C executable configured and built with Xcode 27, passed CTest (1/1), and
emitted the pinned oracle's keyed target GUID. Raw Xcode tree comparisons
were 0/5 exact, with successful configure on four of the five projects.
They still include upstream-generated random object IDs.
The Xcode RunCMake baseline before generator support was 725/5415.
With the initial port, the XcodeProject and GeneratorToolset suites passed
32/66 scored cases. The baseline preceded restoration of the workspace
Ninja path, so suites that switch generators used a different environment.

The `ef2d2a7` follow-up uses absolute Xcode link artifact paths, expands
the Ninja TAPI rule's SDK and tool placeholders, and handles more Xcode
install and regeneration inputs. Both the candidate and oracle built and
passed CTest on a two-target C project. Their keyed GUIDs, product types,
build phase types, configurations, and target dependency edges matched.
Raw Xcode tree comparisons were 0/5 exact with four successful candidate
configures. The full Ninja run passed 5788/5845. The AppleTextStubs suite
passed 25/25, including the 14 cases that failed before the TAPI fix.

The `c969124` Xcode change adds modern shell phases for target and source
commands, per-source compiler settings, and bundle content copy phases.
Linux gates passed with 942/942 Rust tests, 1283/1283 difftest, 538/538
clitest, and 178/178 projdiff. Both the oracle and candidate built a smoke
project in Xcode using a generated C source, a per-source definition, and
a post-build command, then passed CTest (1/1 each). All five Xcode tree
comparisons configured successfully, with 0/5 exact trees. Shared
custom command ownership, DEPFILE, other settings, and exact tree parity
remain open. The full Xcode RunCMake run on `ef2d2a7` passed 4464/5415
scored cases, with 113 additional oracle failures excluded.
The focused run on `c969124` passed 25/48 scored cases. The oracle's
XcodeProject suite timed out before producing 22 other verdicts.

The Mach-O runtime dependency change uses `otool -l` to read dylib loads
and runpaths and resolves the dyld path prefixes while walking the
dependency graph. The native Ninja runtime-dependency suite passed 27/27 on
`681db23`, including the eight cases that failed before the scanner was
implemented.

Xcode now reads the toolset after the toolchain file and issues invalid
toolset diagnostics from the project call. Its install index follows the
single-list format used by the oracle. Darwin CLI help reflects the
generators registered by the native oracle, and the capabilities
comparison includes Xcode on Darwin. GeneratorToolset passed 9/9 in Xcode.
The toolchain and invalid build-system smoke checks matched the oracle.
The full Ninja rerun passed 5797/5845. Remaining Ninja failures are led by
Swift (27 cases).
Linux project comparison initially passed 177/178 with a
`try_compile/try_run_output_variable` stderr difference. The isolated
case and the full rerun passed (1/1 and 178/178).

Xcode object consumers use the native per-configuration object paths
and set linker or libtool flags for object-library contents. Ordinary
external object files are included in the frameworks build phase.
Linux gates passed with 942/942 Rust tests, 1283/1283 difftest, 538/538
clitest, and 178/178 projdiff. On `6ac1dd9`, both CMake binaries built a
native project and passed all four tests. The cases cover linking an object
library directly and through a source expression and a static archive,
plus linking a standalone Mach-O object file. The Xcode ObjectLibrary
suite scored 42/44, up from 18/44 on `ef2d2a7`. Multi-architecture object
installation diagnostics and versioned dylib creation account for the
remaining two failures.

Xcode now sets architecture, SDK, and deployment target through build
settings. Default output directories on embedded Apple platforms retain
the effective platform suffix, and the native install target forwards it
to the generated install script. With `7e5c89b`, both CMake binaries built
and installed an iOS app bundle and its C++ static library with Xcode.
Before the change, the candidate failed the iOS compiler probe because
its Clang command replaced Xcode's selected SDK with the SDK name.
The completed suite logs on `7e5c89b` scored 41/64 for CMakePackage and
36/52 for XcodeProject-Device, up from 3/64 and 3/52 on `ef2d2a7`.

Xcode now exposes the multi-config global property used by modules such
as GoogleTest. Before the property change, GoogleTest reached 84/100 on
`6ac1dd9`, compared with 3/100 on `ef2d2a7`. Xcode's framework build
settings use the selected wrapper and framework version, with a static
Mach-O type for static frameworks.
Kitware's `Tests/Simple` built with both binaries before this change.
Kitware's `Tests/Framework` reproduced the candidate's wrapper path and
signing failures. On `c021628`, Xcode built the shared and static
frameworks at the same paths as the oracle. The complete project still
failed because an ExternalProject custom-command cycle was detected.
All five Xcode tree cases configured on `c021628`. The raw comparisons
were 0/5 exact, with 3, 32, 31, 58, and 61 differing files in
`basic/none`, `basic/c_libs`, `platform/darwin_app`,
`Tests/Simple`, and `Tests/Framework`, respectively.
The completed suite logs on `c021628` scored 100/100 for GoogleTest
and 33/38 for Framework, up from 3/100 and 7/38 on `ef2d2a7`.
Graphviz passed 32/32 on `c021628`.

Versioned shared libraries use Xcode's Mach-O version settings. The
post-build phase creates the soname and linker-name symlinks used by
downstream targets. On `0ed96ac`, both CMake binaries built and passed
CTest on a project with a versioned dylib. The symlink chain and Mach-O
install name matched the oracle. ObjectLibrary reached 43/44, with the
multi-architecture install diagnostic still failing.

Xcode shell phases now follow the source dependencies discovered during
generation. Custom commands with DEPFILE get a stable per-configuration
dependency file in the project consumed by Xcode. On `d971a26c`, both
binaries completed the full `Tests/Framework` build, including
ExternalProject, and both rebuilt a two-stage custom rule after an input
discovered through its depfile changed.
ExternalProject reached 60/63, up from 14/63 on `ef2d2a7`. The three
remaining cases emitted multiple commands for the same output.

The Xcode Swift path emits native Swift sources, compiler flags,
compilation conditions, language version, and whole-module settings.
On `b65bef96`, both CMake binaries built and tested a Swift executable
linked to a Swift static library in Debug and Release. Swift passed 7/7
and CheckSourceCompiles passed 12/12 in Xcode. CheckCompilerFlag passed
9/10 with the header-padding workaround case remaining.

The modern Xcode generator assigns shared custom commands to targets
in dependency order. Targets inherit commands already handled by their
dependencies, and unrelated targets claiming the same command receive
the oracle's duplicate-owner diagnostic. On `ec4ccdbd`, both binaries
emitted one phase for the shared output and built the transitive
consumer. Both rejected the independent-owner variant. ExternalProject
passed 63/63 on the same commit.

The Xcode framework changes place configuration postfixes on the
framework executable, copy deep resources relative to Xcode's resource
directory, and emit framework search paths for compilation and linking.
Native validation is pending.

Xcode validates object install locations using the architecture selected
when enabling the language. The generator also rejects source lists that
vary by configuration, with both lists in the diagnostic. Native checks
are pending.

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

Linux gates for the initial Xcode port passed with 942/942 Rust tests,
1283/1283 difftest, 538/538 clitest, and 178/178 projdiff. The trace-filter
change also passed the audited Linux RunCMake.add_library suite (22/22).

## Xcode generator port, December 2026

The Xcode generator now follows `cmGlobalXCodeGenerator` structurally:

- one `.xcodeproj` per `project()` root (`ProjectMap`), with
  `CMAKE_XCODE_GENERATE_TOP_LEVEL_PROJECT_ONLY`;
- `ALL_BUILD` and `ZERO_CHECK` are real generator-provided utility targets
  (`AddExtraTargets`), so the file API, schemes and dependencies see them;
- `AddDependAndLinkInformation`: the "Link Binary With Libraries" phase
  (`XCODE_LINK_BUILD_PHASE_MODE`), `LIBRARY_SEARCH_PATHS` with CMP0142,
  leftover link items as `OTHER_LDFLAGS` entries, `.xcframework` search
  paths, and the Xcode branches of `cmComputeLinkInformation`;
- `CreateBuildSettings`: header/framework search paths (system and user),
  `LD_RUNPATH_SEARCH_PATHS`, `extraLinkOptions` with `LINKER:` expansion,
  inherited settings, precompiled prefix headers and the
  `AddPchDependencies` skip rule, `xcconfig` base configurations;
- source and `FOLDER` groups, source file types, `CMakeLists.txt` build
  files, `IsExcluded`, interface libraries with sources, and a faithful
  `cmXCodeScheme` (diagnostics, testables, launch/profile actions).

CPack gained the macOS generators `DragNDrop` (including SLA resources
through `hdiutil udifrez`), `Bundle` and `productbuild`.

Results on `exhibit-mac` (macOS 27.2, Xcode 27.0), Xcode generator,
scored against the Xcode-configured Kitware 4.1.0 oracle: the full RunCMake
lane passed 5,704 of 5,710 eligible cases at `bb0e89a`; the remaining
CMP0115 and `ExcludeFromAll` cases pass at `a4d6a086` (131/131 in the
affected suites). The two `pax-zstd` archive cases differ only by the
Zstandard frame checksum flag: Homebrew libarchive 3.8.2 and later always
writes checksums, while Kitware CMake vendors libarchive 3.7.9. The Rust
port loads the system libarchive, so byte-identical Zstandard archives on
macOS need a libarchive older than 3.8.2.

The Ninja lane on the same host passed 6,101 of 6,106 eligible cases at
`a4d6a086`. The failures are the three `pax-zstd` archive cases (the
system libarchive delegates Zstandard to the external `zstd` program) and
`target_link_options` `LINKER_expansion-LINKER_NESTED{,_SHELL}`, where the
Apple `-Xlinker` wrapper re-expands a nested `LINKER:` prefix.

### Final results at `cfd8b7c1`

The nested `LINKER:` cases were a double resolution of `LINK_OPTIONS`
wrappers (once in the usage evaluation, once in the flag builder), visible
only with Apple's separated `-Xlinker` wrapper; they are fixed. For the
Zstandard cases, the Rust `cmake` now loads a libarchive installed next to
the executable before the system one, as Windows does with `archive.dll`;
the validation stage installs libarchive 3.7.9, the version CMake bundles.

| Lane | Result |
|---|---:|
| RunCMake, Xcode generator | **5,709 / 5,709** |
| RunCMake, Ninja generator | **6,106 / 6,106** |
