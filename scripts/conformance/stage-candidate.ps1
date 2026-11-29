param(
    [Parameter(Mandatory=$true)][string]$Binary,
    [Parameter(Mandatory=$true)][string]$Prefix,
    [string]$ReferencePrefix = 'C:\cmake-4.1.0'
)
$ErrorActionPreference = 'Stop'
if (!(Test-Path -LiteralPath $Binary -PathType Leaf)) {
    throw "Expected an executable file: $Binary"
}
if (Test-Path -LiteralPath $Prefix) {
    throw "Stage into a new prefix: $Prefix"
}
New-Item -ItemType Directory -Force (Join-Path $Prefix 'bin') | Out-Null
New-Item -ItemType Directory -Force (Join-Path $Prefix 'share\cmake-4.1') | Out-Null
Copy-Item -LiteralPath $Binary -Destination (Join-Path $Prefix 'bin\cmake.exe')
foreach ($tool in @('ctest.exe', 'cpack.exe', 'cmake-gui.exe')) {
    $referenceTool = Join-Path $ReferencePrefix "bin\$tool"
    if (Test-Path -LiteralPath $referenceTool -PathType Leaf) {
        Copy-Item -LiteralPath $referenceTool -Destination (Join-Path $Prefix "bin\$tool")
    }
}
foreach ($dir in @('Help', 'Modules', 'Templates')) {
    $source = Join-Path $ReferencePrefix "share\cmake-4.1\$dir"
    if (!(Test-Path -LiteralPath $source -PathType Container)) {
        throw "Missing reference CMake data directory: $source"
    }
    Copy-Item -LiteralPath $source -Destination (Join-Path $Prefix 'share\cmake-4.1') -Recurse
}
