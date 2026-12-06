# Fake Green Hills MULTI toolchain

This fixture is **not** a Green Hills compiler or IDE.  `comp_202415/ccarm`
and `comp_202415/cxarm` are small host-compiler wrappers that predefine only
the identification macros inspected by upstream CMake's
`Modules/Compiler/GHS-DetermineCompiler.cmake` (`__ghs__` and
`__GHS_VERSION_NUMBER`).  They otherwise delegate compilation and linking to
the host `gcc`/`g++`.  `comp_202415/gbuild` is a no-op build-program stub.

The directory layout reproduces the pieces the generator searches for: a
`comp_202415` toolset under `GHS_TOOLSET_ROOT` and an `int1144` INTEGRITY OS
directory under `GHS_OS_ROOT`.  It exists so the Kitware oracle and the Rust
implementation run the same deterministic compiler identification and emit
comparable `.gpj` project trees without requiring a Green Hills license.
It does not validate Green Hills compilation, linking, debugging, or IDE
behavior.

Typical use from a build tree comparison is:

```sh
TOOLSET="$PWD/tests/toolchains/ghs-fake"
cmake -G "Green Hills MULTI" -T comp_202415 \
  -DGHS_TOOLSET_ROOT="$TOOLSET" -DGHS_OS_ROOT="$TOOLSET" \
  -DCMAKE_C_COMPILER="$TOOLSET/comp_202415/ccarm" \
  -DCMAKE_CXX_COMPILER="$TOOLSET/comp_202415/cxarm" \
  -S <source> -B <build>
```
