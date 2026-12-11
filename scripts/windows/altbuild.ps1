# Windows VM: compare MinGW, MSYS, NMake JOM, NMake and Ninja trees against the
# Kitware oracle, building each side with its own tools and running ctest.
# -Sync fetches branch `vsl` from C:\wp.bundle and rebuilds first. Logs: C:\wp-logs\<Tag>.
param([string]$Tag = 'alt', [switch]$Sync)
$ErrorActionPreference='Continue'
$machine=[Environment]::GetEnvironmentVariable('Path','Machine') + ';' + $env:USERPROFILE + '\.cargo\bin'
$L = "C:\wp-logs\$Tag"
New-Item -ItemType Directory -Force $L | Out-Null
Set-Location C:\src\cmake-rust
if ($Sync) {
  $dirty = git status --porcelain
  if ($LASTEXITCODE -ne 0 -or $dirty) { throw "Expected a clean Windows checkout" }
  git fetch C:\wp.bundle refs/heads/vsl
  if ($LASTEXITCODE -ne 0) { throw "Bundle fetch failed" }
  git checkout --detach FETCH_HEAD
  if ($LASTEXITCODE -ne 0) { throw "Checkout failed" }
  $env:Path = $machine
  cmd /c "`"C:\BuildTools\VC\Auxiliary\Build\vcvars64.bat`" >nul && cargo build --release --locked -j2" *> "$L\build.log"
  if ($LASTEXITCODE -ne 0) { Get-Content "$L\build.log" -Tail 30; exit 1 }
  "build exit $LASTEXITCODE" | Out-File -Encoding utf8 "$L\build-exit.txt"
  Copy-Item C:\tools\libcurl-x64.dll,C:\tools\archive.dll C:\src\cmake-rust\target\release\ -Force
}
# The oracle install has cmake-gui.exe next to cmake.exe, which sets
# CMAKE_EDIT_COMMAND; give the candidate the same sibling.
Copy-Item C:\cmake-4.1.0\bin\cmake-gui.exe C:\src\cmake-rust\target\release\ -Force
$env:PYTHONUTF8='1'
$env:CMAKE_RUST_ORACLE='C:\cmake-4.1.0\bin\cmake.exe'
$env:CMAKE_RUST_DATA_ROOT='C:\cmake-4.1.0\share\cmake-4.1'
$cases = @('basic/c_libs','makefiles/custom_command_program_relative','makefiles/custom_command_newline','makefiles/subdir_shared_codemodel','install/subdir_dest','install/dll','try_compile/static_lib','targets/custom','targets/object_files','makefiles/ctest_arguments','platform/windows_dll','platform/windows_exe_exports','platform/windows_export_all')
function Run($g, $path, $extra) {
  $env:Path = $path
  $t = ($g -replace ' ','')
  $work = "C:\altbuild-$t"
  if (Test-Path $work) { Remove-Item $work -Recurse -Force }
  $args = @('scripts\nmakediff.py','--oracle-cmake','C:\cmake-4.1.0\bin\cmake.exe','--candidate-cmake','C:\src\cmake-rust\target\release\cmake.exe','--case-root','tests\projects','--work-root',$work,'--cases') + $cases + @('--generator',$g,'--build','--ctest','--max-files','6','--max-lines','40') + $extra
  & python @args 2>&1 | Out-File -Encoding utf8 "$L\$t.txt"
  "$g exit $LASTEXITCODE : $(Get-Content "$L\$t.txt" -Tail 1)" | Out-File -Append -Encoding utf8 "$L\summary.txt"
}
"start $(git log --oneline -1)" | Out-File -Encoding utf8 "$L\summary.txt"
Run 'MinGW Makefiles' ("C:\msys64\ucrt64\bin;" + $machine) @('--cmake-arg=-DCMAKE_C_COMPILER=gcc','--cmake-arg=-DCMAKE_CXX_COMPILER=g++')
Run 'MSYS Makefiles' ("C:\msys64\usr\bin;" + $machine) @('--cmake-arg=-DCMAKE_C_COMPILER=gcc','--cmake-arg=-DCMAKE_CXX_COMPILER=g++')
$env:Path = $machine
cmd /c '"C:\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && set' | % { if ($_ -match '^([^=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($matches[1], $matches[2]) } }
Run 'NMake Makefiles JOM' ("C:\jom;" + $env:Path) @('--cmake-arg=-DCMAKE_C_COMPILER=cl','--cmake-arg=-DCMAKE_CXX_COMPILER=cl')
Run 'NMake Makefiles' $env:Path @('--cmake-arg=-DCMAKE_C_COMPILER=cl','--cmake-arg=-DCMAKE_CXX_COMPILER=cl')
Run 'Ninja' $env:Path @('--cmake-arg=-DCMAKE_C_COMPILER=cl','--cmake-arg=-DCMAKE_CXX_COMPILER=cl')
"done" | Out-File -Append -Encoding utf8 "$L\summary.txt"

