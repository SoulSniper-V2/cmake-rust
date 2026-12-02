# Known gaps

Divergences from the pinned upstream (Kitware CMake 4.1.0, rev 2a2c2e0b)
that are understood but not yet faithfully ported. Each entry names the
upstream semantics, the corresponding Rust computations, and measured
evidence, so a later port can implement the faithful structure.

## DEPRECATION warning frequency for linked targets

### Upstream semantics

The warning is issued exactly once per `cmGeneratorTarget::ResolveLinkItem`
call, at `Source/cmGeneratorTarget_Link.cxx:1300-1340`: when a link item
resolves to a target whose `DEPRECATION` property is set, an
`AUTHOR_WARNING` is issued at the link item's backtrace. There is no other
emission site — in particular nothing in generator-expression evaluation
(`cmGeneratorExpression*.cxx`) diagnoses deprecated link items.

The visible warning count is therefore fully determined by *which
computations resolve link items and how their results are cached*:

- `cmGeneratorTarget::GetLinkImplementation` (`cmGeneratorTarget_Link.cxx:974-1002`)
  memoizes into two maps keyed by upper-cased config:
  `LinkImplMap` (`UseTo::Link`) and `LinkImplUsageRequirementsOnlyMap`
  (`UseTo::Compile`), declared at `cmGeneratorTarget.h:1365-1367`. The first
  computation of each (config, usage) pair resolves every implementation
  link item once; later lookups in the same map are cache hits and emit
  nothing. `secondPass == true` (linker-language second passes) deliberately
  resets the entry and recomputes.
- `cmGeneratorTarget::GetLinkInterfaceLibraries` (`cmGeneratorTarget_Link.cxx:736-775`)
  memoizes per config into `cmHeadToLinkInterfaceMap` keyed by *head
  target* (`cmGeneratorTarget.h:1225-1231`); when the interface has no
  head-sensitive genex, the first computed entry is reused across heads
  (`hm.begin()->first` reuse at the top of the function).
- Call sites that drive these computations include:
  - compile-feature / compile-information evaluation:
    `cmGeneratorTarget.cxx:1216-1226` (implementation closure and
    implementation with `UseTo::Compile`)
  - RPATH / null-implied checks: `cmGeneratorTarget.cxx:4883`
    (`UseTo::Link`)
  - link dependency analysis: `cmComputeLinkDepends.cxx:1009`
    (implementation, `UseTo::Link`) and `cmComputeLinkDepends.cxx:865,945,1670`
    (interface of each linked target)
  - transitive usage-requirement evaluation when consumers compile:
    interface closure at `cmGeneratorTarget_Link.cxx:301-316`
  - `cmGeneratorTarget::DiscoverSyntheticTargets`
    (`cmGeneratorTarget.cxx:5010-5022`): calls
    `ComputeLinkImplementationLibraries` into a *local, unmemoized*
    `cmOptionalLinkImplementation` — a real extra resolution pass that
    neither reads nor populates the memoized maps
  - export file generation, which evaluates the link interface of exported
    targets (emissions there can carry no backtrace when the item's
    backtrace does not survive the interface copy)
- Cache epochs: `ClearSourcesCache` (`cmGeneratorTarget.cxx:529`) and
  `ClearLinkInterfaceCache` (`cmGeneratorTarget.cxx:552`) drop the memoized
  state; `AddAutomaticSources` (unity build, PCH) and Qt autogen
  initialization invoke them, so targets with those features recompute —
  and re-emit — in a later epoch.
- Ninja Multi-Config evaluates per configuration, scaling counts by the
  number of active configurations (with an extra empty-config pass in some
  shapes).

### Rust-side correspondence today

`src/generator/link.rs` now routes implementation and interface item
resolution through generation-cache entries shaped like upstream's maps:
implementations are keyed by target, upper-cased configuration and
compile/link usage; interfaces are keyed by owner, configuration, usage and
head, with reuse of the first head when the first interface was not
head-sensitive. Entries are marked in-progress before computation, so
recursive reads observe the empty in-progress entry instead of recursively
recomputing forever. Synthetic-target discovery deliberately recomputes its
top-level implementation in an unmemoized local pass while interfaces reached
below it still use the persistent caches.

The generation pipeline now preserves these caches across the mutating
pre-generation phases, computes compile-feature usage requirements before
`AddAutomaticSources`, and ends the source/interface cache epochs after
automatic-source mutation. Source-cache invalidation also drops the Rust
analogues of upstream's implementation closures, linker-language result and
compile/link usage-property caches. Qt autogen's all-config compile-language
probe is a real source computation and cache-clearing epoch; source-resolution
errors raised there still continue to the normal missing-sources pass.

Generator-expression evaluation now preserves an important upstream side
effect: constructing a root `cmGeneratorExpressionDAGChecker` performs the
custom-transitive-property lookup even for plain or empty input. For a
non-built-in property this computes both the link-use and compile-use custom
transitive closures (in the build or interface form appropriate to the
property). Compatible-interface checking likewise evaluates an unset
`INTERFACE_POSITION_INDEPENDENT_CODE` as empty, as upstream's
`getTypedProperty` does. These are real memoized link computations and are
part of the resolution frequency; they are not count-fitting emissions.

The remaining structure is still incomplete:

- linker-language second-pass resets now exist for the implementation and
  transitively visited interface entries, but linker-language selection still
  uses legacy closure queries rather than upstream's single memoized
  `ComputeLinkClosure` object
- linker-language, closure-language and export queries now use the memoized
  link implementation closure, but `src/generator/target.rs` still has legacy
  `link_closure_entries` logic in source-interface handling instead of using
  closure items with their upstream link-item backtraces
- interface computation is still principally the libraries/direct-include/
  direct-exclude phase; pieces of `ComputeLinkInterface` such as propagated
  implementation languages, shared-library runtime dependencies and static
  library multiplicity are not all represented in that memoized object.
  Link-closure language collection does drive the implementation lookup
  `ComputeLinkInterface` performs for static and shared libraries;
  `cmComputeLinkDepends` still does not (no probe has shown that order
  to be observable there, because language collection runs first)
- export generation and some legacy callers still need audit for places where
  they read raw interface properties rather than driving the memoized
  interface computation

### Measured probe counts (warnings per configure)

Measured 2026-12-01 against the pinned oracle; "order" means the sequence of
warning backtraces is identical too.  Each shape is one project with a
deprecated static library `dep`.

| shape | Ninja (oracle / candidate) | Ninja Multi-Config | Unix Makefiles |
| --- | --- | --- | --- |
| direct public link into static library | 9 / 9, order | 21 / 21, order | 9 / 9, order |
| executable consuming a public dependency | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| interface dependency chain (INTERFACE lib + exe) | 4 / 4, order | 12 / 12, order | 4 / 4, order |
| install(EXPORT) of a deprecated target | 9 / 9, order | 21 / 21, order | 9 / 9, order |
| interface-only link, exported, no consumer | 2 / 2, order | 6 / 6, order | 2 / 2, order |
| executable PRIVATE link | 7 / 7, order | 15 / 15, order | 7 / 7, order |
| shared PRIVATE / static PRIVATE | 7 / 7, 8 / 8 | 15 / 15, 18 / 18 | 7 / 7, 8 / 8 |
| `$<LINK_ONLY:>` / `$<COMPILE_ONLY:>` | 7 / 7, 3 / 3 | 15 / 15, 7 / 7 | 7 / 7, 3 / 3 |
| unity build of the consumer | 9 / 9, order | 19 / 19, order | 9 / 9, order |
| unity, PCH, PCH-reuse and plain consumers | 31 / 31, order | 75 / 75, order | 31 / 31, order |
| OBJECT library PRIVATE link | 6 / 6, order | 16 / 16, order | 6 / 6, order |
| two executables over one public dependency | 18 / 18, order | 42 / 42, order | 18 / 18, order |
| shared library with `LINK_INTERFACE_MULTIPLICITY` | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| genex reads of link properties, `file(GENERATE)` | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| `export(TARGETS)` with a CXX-linked consumer | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| interface library into a shared library | 4 / 4, order | 12 / 12, order | 4 / 4, order |
| ALIAS / IMPORTED deprecated target | 7 / 7, order | 15 / 15, order | 7 / 7, order |
| `$<LINK_LIBRARY:WHOLE_ARCHIVE,dep>` | 7 / 7, order | 15 / 15, order | 7 / 7, order |
| directory `link_libraries(dep)` | 16 / 16, order | 36 / 36, order | 16 / 16, order |
| MODULE library and OBJECT `INTERFACE` link | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| consumer and static dependency in a subdirectory | 18 / 18, order | 42 / 42, order | 18 / 18, order |
| shared library chain with PRIVATE deprecated link | 7 / 7, order | 15 / 15, order | 7 / 7, order |
| `$<$<CONFIG:Debug>:dep>` in a public link | 0 / 0 | 11 / 11, order | 0 / 0 |
| cyclic static libraries | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| INTERFACE IMPORTED target linking `dep` | 2 / 2, order | 6 / 6, order | 2 / 2, order |
| install(EXPORT) with a custom target reading `dep` | 7 / 7, order | 15 / 15, order | 7 / 7, order |
| IMPORTED GLOBAL static library linking `dep`, two consumers | 2 / 2, order | 6 / 6, order | 2 / 2, order |
| executable with `ENABLE_EXPORTS` linked by a MODULE | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| compile features on `dep` and its consumer | 11 / 11, order | 27 / 27, order | 11 / 11, order |
| `CMAKE_LINK_LIBRARIES_ONLY_TARGETS` | 7 / 7, order | 15 / 15, order | 7 / 7, order |
| deprecated shared library with `SOVERSION` beside `dep` | 22 / 22, order | 54 / 54, order | 22 / 22, order |

The fixes that closed the earlier differences: the AUTOGEN compile-language
probe now computes with the persistent generation caches (its
`ClearSourcesCache` keeps the link interface maps), compile-feature
computation runs target by target and then configuration by configuration
like `cmLocalGenerator::ComputeTargetCompileFeatures`, its diagnostics are
issued before `TraceDependencies` reports its own, and export generation
computes `GetCustomTransitiveProperties(config, Interface)` from the
memoized link interface closure for link and compile usage.
`AddAutomaticSources` now runs for every target that can compile sources
(not only when some target uses unity builds or precompiled headers) with
the persistent caches: each `AddSource` clears that target's sources cache,
`AddPchDependencies` applies each configuration's sources before computing
the next configuration, and the epoch always ends by clearing every
target's sources and link-interface caches.  Fixtures:
`link/deprecation_frequency`, `link/deprecation_unity_pch`,
`export/custom_transitive_interface`.  `GetSourceFilePaths` skips
`AddObjectEntries`, and with it the link-time implementation lookup, for
OBJECT libraries (`link/deprecation_object_library`).  Link-closure
language collection (`cmTargetCollectLinkLanguages`) computes each static or
shared dependency's link implementation right after its interface libraries,
as `GetLinkInterface` -> `ComputeLinkInterface` does
(`link/deprecation_link_closure`; the warning order differs otherwise under
Ninja Multi-Config), but only the first time an interface entry is completed
(`AllDone`), which `ClearSourcesCache` does not reset
(`link/deprecation_interface_all_done`).  The epoch ends by clearing only non-imported targets
(each local generator's `GeneratorTargets`), so an imported target's link
interface is resolved only once (`link/deprecation_imported_interface`).
An imported target's `IMPORTED_LINK_DEPENDENT_LIBRARIES` are resolved in
its memoized interface after the libraries
(`link/deprecation_imported_shared_deps`).

`scripts/fuzz_project.py --deprecation` marks one or two random targets
deprecated, so each fuzz case compares the full warning sequence.  Seeds
15000 and 16000 (150 cases each, `--cxx`) found differences that were traced
with gdb backtraces of `cmake::IssueMessage` in the unstripped oracle, and
fixed:

- `cmComputeLinkDepends` evaluates `LINK_LIBRARY_OVERRIDE` (constructing its
  DAG checker and the custom-transitive closure lookups) only when the
  property is set (`link/deprecation_unset_link_override`).
- `AddPchDependencies` applies each language's `AddSource` calls, and their
  cache clears, before the next language's `GetPchSource`, and
  `GetPchFile` with `CMAKE_LINK_PCH` names the object from the real sources
  (`link/deprecation_pch_languages`, `link/deprecation_link_pch`).
- `CheckTargetsForMissingSources` computes every configuration of each
  target in one loop (`link/deprecation_all_config_sources`).
- `ComputeLinkClosure` runs for targets with `LINKER_LANGUAGE` or `HAS_CXX`;
  those only skip the selection and the second pass
  (`link/deprecation_linker_language_closure`).

After these, both seeds give 0 failures with Ninja, Ninja Multi-Config and
Unix Makefiles.

Seed 17000 (200 cases, `--deprecation --cxx --build-types`, run with the
File API queries the fuzzer writes) started at 33 Ninja, 36 Unix Makefiles
and 2 Ninja Multi-Config failures.  The causes, each with a fixture that
fails before the fix:

- The File API's configuration is the top directory's, while each local
  generator generates with its own `CMAKE_BUILD_TYPE`; the generation-time
  caches (link closures, link information, diagnostics already issued) are
  kept for the File API instead of being recomputed
  (`link/deprecation_directory_configs`,
  `link/deprecation_fileapi_directory_config`,
  `link/deprecation_fileapi_archive_link`,
  `link/deprecation_link_closure_kept`).
- `$<TARGET_OBJECTS:...>` from `AddObjectEntries` makes the consumer's
  sources configuration-dependent only when the object library's own
  sources are (`link/deprecation_object_library_context`).
- Preinstall rules evaluate `NeedRelinkBeforeInstall` in the directory's own
  configuration (`link/deprecation_preinstall_config`), and
  `EXCLUDE_FROM_ALL` is evaluated with its own DAG checker
  (`link/deprecation_exclude_from_all_dag`).
- AUTOGEN target probing that reports a generator-expression error no
  longer aborts generation (`genex/target_objects_unknown_continues`).
- `GetIncludeDirectories` runs the ISPC include-directory step, with its
  `ISPC_HEADER_DIRECTORY` DAG checker and link implementation closures, for
  every target that compiles sources, whether or not ISPC is enabled
  (`link/deprecation_ispc_header_dag`).
- The link interface `AllDone` flag above (`link/deprecation_interface_all_done`).

After these, seed 17000 gives 0 of 200 failures with Ninja, Ninja
Multi-Config and Unix Makefiles.

More surgical oracle data points from earlier probing (single-config,
deprecated target is a static library in all cases): executable PRIVATE 7,
shared PRIVATE 7, static PRIVATE 8, object PRIVATE 6, `$<LINK_ONLY:>` 4,
`$<COMPILE_ONLY:>` 3, pure interface-only non-exported shapes 0; unity
build of the consumer raises the count (cache-clear epoch), two consumers
scale linearly per link item.

### What a faithful port requires

Finish routing every computation that needs link items through the
upstream-shaped caches, replace the remaining legacy link-closure queries,
complete the non-library phases of `ComputeLinkInterface`, and let export generation drive
the memoized interface computation. Each emission must come from a real
resolution pass; aggregating counts into one computation is curve-fitting
and was explicitly rejected. A multiplicative fit based on the probes above
(reverted commits `3a0ffa4`/`ce0bc8c` on
`t3/install-export-interaction-diffs`) matches the probed shapes but is
wrong in unprobed ones and must not be restored.
