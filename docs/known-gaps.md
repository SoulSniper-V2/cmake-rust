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

`src/generator/link.rs` resolves implementation and interface items in
`implementation()` / `interface()` (the deprecation check mirroring
`ResolveLinkItem` is at the item resolution, currently emitted from the
single resolution site around `src/generator/link.rs:901`). The Rust
generator does not reproduce upstream's pass structure:

- there is no memoization keyed by (config, usage) or by head target, so
  every consumer that needs a dependency's interface or implementation
  re-resolves it and re-emits — this is why consumer scenarios *overcount*
- several upstream passes that perform real resolutions (compile-feature
  computation as a distinct pass, RPATH checks, the unmemoized
  `DiscoverSyntheticTargets` pass, per-language second passes, cache-clear
  epochs from unity/PCH/autogen) either do not exist as separate Rust
  computations or reuse already-computed results — this is why direct
  shapes *undercount*
- export generation reads raw interface properties instead of driving the
  memoized interface computation, so interface-only exported targets emit
  nothing where upstream emits during export generation

### Measured probe counts (warnings per configure, Ninja unless noted)

| shape | oracle | candidate |
| --- | --- | --- |
| direct public link into static library | 9 | 5 |
| executable consuming a public dependency | 11 | 19 |
| interface dependency chain (INTERFACE lib + exe) | 4 | 13 |
| install(EXPORT) of a deprecated target | 9 | 5 |
| interface-only link, exported, no consumer | 2 | 0 |
| executable PRIVATE link | 7 | 7 |
| direct public link, Ninja Multi-Config | 21 | 15 |

More surgical oracle data points from earlier probing (single-config,
deprecated target is a static library in all cases): executable PRIVATE 7,
shared PRIVATE 7, static PRIVATE 8, object PRIVATE 6, `$<LINK_ONLY:>` 4,
`$<COMPILE_ONLY:>` 3, pure interface-only non-exported shapes 0; unity
build of the consumer raises the count (cache-clear epoch), two consumers
scale linearly per link item.

### What a faithful port requires

Route every computation that needs link items through a `GenCtx`-level
cache keyed exactly like upstream ((config, usage) for implementations;
(config, usage, head) with head-insensitive reuse for interfaces), perform
the same distinct passes upstream performs at the same points — compile
features, dependency analysis, link information, RPATH checks, the
unmemoized synthetic-discovery pass, per-config evaluation — implement the
cache-clear epochs of `AddAutomaticSources`/autogen, and let export
generation drive the memoized interface computation. Each emission must
come from a real resolution pass; aggregating counts into one computation
is curve-fitting and was explicitly rejected. A multiplicative fit based
on the probes above (reverted commits `3a0ffa4`/`ce0bc8c` on
`t3/install-export-interaction-diffs`) matches the probed shapes but is
wrong in unprobed ones and must not be restored.
