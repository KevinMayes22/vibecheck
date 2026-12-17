<#
.SYNOPSIS
  Builds the unsigned per-user NSIS installer: quality gates, release build, bundled-DLL check, installer path + SHA-256.
.PARAMETER SkipGates
  Skip fmt/clippy/test/pnpm gates (build only).
#>
param([switch]$SkipGates)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Step($name, [scriptblock]$body) {
  Write-Host "`n== $name" -ForegroundColor Cyan
  & $body
  if ($LASTEXITCODE -ne 0) { throw "$name failed (exit $LASTEXITCODE)" }
}

if (-not $SkipGates) {
  Step 'cargo fmt'    { cargo fmt --all --check }
  Step 'cargo clippy' { cargo clippy --workspace --all-targets -- -D warnings }
  Step 'cargo test'   { cargo test --workspace }
  Step 'pnpm build'   { pnpm build }
  Step 'pnpm test'    { pnpm test }
}

# DirectML.dll is copied into target\release by the ort build script (copy-dylibs).
Step 'cargo build --release' { cargo build --release -p vibecheck }

$stage = Join-Path $root 'src-tauri\release-stage'
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory $stage | Out-Null

$dml = Join-Path $root 'target\release\DirectML.dll'
if (-not (Test-Path $dml)) { throw "DirectML.dll not found at $dml" }
Copy-Item $dml $stage

# App-local VC++ runtime: a per-user install cannot run the VC++ redistributable. Prefer the Visual Studio redist copy.
$crt = @('msvcp140.dll', 'msvcp140_1.dll', 'vcruntime140.dll', 'vcruntime140_1.dll')
$vsRoots = @($env:ProgramFiles, ${env:ProgramFiles(x86)}) | Where-Object { $_ }
$vsRedist = $vsRoots | ForEach-Object { Get-ChildItem "$_\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT" -ErrorAction SilentlyContinue } |
  Sort-Object FullName | Select-Object -Last 1
if (-not $vsRedist) { throw 'VC++ redist folder (VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT) not found under Program Files; install the Visual Studio C++ workload' }
$crtDir = $vsRedist.FullName
Write-Host "VC++ runtime from $crtDir"
foreach ($f in $crt) { Copy-Item (Join-Path $crtDir $f) $stage }

Step 'third-party notices' { node scripts/gen-notices.mjs (Join-Path $stage 'THIRD-PARTY-NOTICES.txt') }

Step 'pnpm tauri build' { pnpm tauri build --config src-tauri/tauri.release.conf.json }

# Every non-system DLL the real exe imports must be bundled.
$exe = Join-Path $root 'target\release\vibecheck.exe'
$dumpbin = $vsRoots | ForEach-Object { Get-ChildItem "$_\Microsoft Visual Studio\*\*\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" -ErrorAction SilentlyContinue } |
  Sort-Object FullName | Select-Object -Last 1
if (-not $dumpbin) { throw 'dumpbin.exe not found: cannot verify the bundled DLLs' }
Write-Host "`n== dependents of vibecheck.exe" -ForegroundColor Cyan
$deps = & $dumpbin.FullName /dependents $exe | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
foreach ($d in $deps) {
  $where = if (Test-Path (Join-Path $stage $d)) { 'bundled' }
           elseif ($d -like 'api-ms-win-*' -or (Test-Path "$env:SystemRoot\System32\$d")) { 'system' }
           else { 'MISSING' }
  Write-Host ("{0,-28} {1}" -f $d, $where)
  if ($where -eq 'MISSING') { throw "$d is imported by vibecheck.exe but not bundled" }
}

$installer = Get-ChildItem (Join-Path $root 'target\release\bundle\nsis\*-setup.exe') | Sort-Object LastWriteTime | Select-Object -Last 1
$hash = (Get-FileHash $installer.FullName -Algorithm SHA256).Hash.ToLower()
Write-Host "`nInstaller: $($installer.FullName)"
Write-Host ("Size:      {0:N0} bytes" -f $installer.Length)
Write-Host "SHA-256:   $hash"
