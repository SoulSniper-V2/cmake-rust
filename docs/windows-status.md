# Windows port status

Current branch state (interim):

- `cargo build --release --locked -j4`: passes on Windows Server 2025 with MSVC Build Tools 2022.
- `cargo test --release --locked -j4`: 892 passed, 50 failed.
- `scripts/difftest.py` on Windows against `C:\cmake-4.1.0\bin\cmake.exe`: 985/1288 passed.
- `scripts/clitest.py` on Windows has not yet been run.

Linux gates remain green: 942/942 unit tests, 1288/1288 difftest, 540/540 clitest, 187/187 projdiff.

Known major areas needing work:

1. Windows path resolution (`cmPathResolver`): drive-letter, root-relative, UNC, per-drive working-directory, symlink, and on-disk-case semantics need the upstream Windows algorithm. This is expected to account for many file/find/REAL_PATH differences.
2. `cmake_path`: command operations still use the POSIX-only implementation in several places. Windows drive/UNC root semantics, native separators, list conversion separators, and MSVC `std::filesystem::hash_value` behavior differ.
3. Many configure/file differences are expected to improve after the completed text-mode newline and relative-symlink fixes are synchronized to the VM and re-measured.
4. Unit-test failures include both genuine port gaps and POSIX-specific fixture expectations that need platform-conditioned expected results. Generator oracle failures need individual triage after path resolution is fixed.
5. Windows `clitest`, project generation comparisons, RunCMake-style tests, and the Visual Studio generator remain outstanding.
