# Windows VM: fetch branch `vsl` from C:\wp.bundle, rebuild, and compare
# Visual Studio 2022/2019/2017/2015 trees, builds and ctest results against
# the Kitware oracle. Logs: C:\wp-logs\<Tag>.
param([string]$Tag = 'vsl')
$ErrorActionPreference='Continue'
$env:Path=[Environment]::GetEnvironmentVariable('Path','Machine') + ';' + $env:USERPROFILE + '\.cargo\bin'
cmd /c '"C:\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && set' | % { if ($_ -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($matches[1], $matches[2]) } }
Set-Location C:\src\cmake-rust
$dirty = git status --porcelain
if ($LASTEXITCODE -ne 0 -or $dirty) { throw "Expected a clean Windows checkout" }
git fetch C:\wp.bundle refs/heads/vsl
if ($LASTEXITCODE -ne 0) { throw "Bundle fetch failed" }
git checkout --detach FETCH_HEAD
if ($LASTEXITCODE -ne 0) { throw "Checkout failed" }
$L = "C:\wp-logs\$Tag"
New-Item -ItemType Directory -Force $L | Out-Null
"HEAD $(git log --oneline -1)" | Out-File -Encoding utf8 "$L\summary.txt"
cargo build --release --locked -j2 *> "$L\build.log"
if ($LASTEXITCODE -ne 0) { Get-Content "$L\build.log" -Tail 30; exit 1 }
"build exit $LASTEXITCODE" | Out-File -Append -Encoding utf8 "$L\summary.txt"
Copy-Item C:\tools\libcurl-x64.dll C:\src\cmake-rust\target\release\ -Force
Copy-Item C:\tools\archive.dll C:\src\cmake-rust\target\release\ -Force
$env:PYTHONUTF8='1'
$env:CMAKE_RUST_ORACLE='C:\cmake-4.1.0\bin\cmake.exe'
$env:CMAKE_RUST_DATA_ROOT='C:\cmake-4.1.0\share\cmake-4.1'
$env:CMAKE_RUST_TEST_PATH='C:\Windows\System32'
$cases = @('makefiles/custom_command_newline','targets/custom','basic/c_libs','platform/windows_dll','platform/windows_exe_exports','platform/windows_export_all','try_compile/static_lib','makefiles/subdir_shared_codemodel','targets/object_files','platform/vs_compile_flags','install/dll','install/subdir_dest','makefiles/ctest_arguments')
foreach ($g in @('Visual Studio 17 2022','Visual Studio 16 2019','Visual Studio 15 2017','Visual Studio 14 2015')) {
  $t = ($g -replace ' ','')
  $args = @('scripts\nmakediff.py','--visual-studio','--vs-generator',$g,'--case-root','tests\projects','--work-root',"C:\vsl-$t",'--oracle-cmake','C:\cmake-4.1.0\bin\cmake.exe','--candidate-cmake','C:\src\cmake-rust\target\release\cmake.exe','--cases') + $cases + @('--max-files','8','--max-lines','60')
  & python @args 2>&1 | Out-File -Encoding utf8 "$L\$t.txt"
  "$g exit $LASTEXITCODE : $(Get-Content "$L\$t.txt" -Tail 1)" | Out-File -Append -Encoding utf8 "$L\summary.txt"
}
"done" | Out-File -Append -Encoding utf8 "$L\summary.txt"

