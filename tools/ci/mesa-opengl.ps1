# Puts Mesa's software OpenGL (`opengl32.dll` and the driver it loads, `libgallium_wgl.dll`)
# next to the test binaries of the Windows CI job (#93).
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\ci\mesa-opengl.ps1 <cache-dir> <dir>...
#
# The runner is Windows Server Core, which has no opengl32.dll at all. The test binaries
# delay-load it (.cargo/config.toml), and wgpu's GL backend reports a missing one as an
# unavailable backend, so the renderer tests load either way; with Mesa's they also get a GL
# adapter (llvmpipe, the CPU renderer, as lavapipe is on Linux) for the tests that draw with
# wgpu. Nothing is installed on the runner: the DLLs are copied into the given directories
# (the target dir's debug, debug\deps and debug\examples), which the loader searches first.
#
# Pinned: mesa-dist-win 26.3.1 (https://github.com/pal1000/mesa-dist-win, the MSVC release
# build, x64), unpacked with 7-Zip's standalone 7zr.exe 26.05 (https://github.com/ip7z/7zip).
# The archive, 7zr.exe and both DLLs are checked against their SHA-256; to move to a newer
# Mesa, change the version and all four checksums together. Kept in <cache-dir> between runs.
# Windows PowerShell 5.1; ASCII only. Fails (exit 1) when a download or a checksum fails.

param(
  [Parameter(Mandatory = $true)][string]$Cache,
  [Parameter(Mandatory = $true, ValueFromRemainingArguments = $true)][string[]]$Dest
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$MesaVersion = '26.3.1'
$MesaUrl = "https://github.com/pal1000/mesa-dist-win/releases/download/$MesaVersion/mesa3d-$MesaVersion-release-msvc.7z"
$MesaSha = '64e84cf13d67dd354640bf443ed0445e6a83afd06a5729f0750b3744d633b3f1'
$SevenZipUrl = 'https://github.com/ip7z/7zip/releases/download/26.05/7zr.exe'
$SevenZipSha = '9bf582b894dfa665f852d7e9112b02290a1c303c2d95a21fcdc41ffcb03143b7'
$Dlls = [ordered]@{
  'opengl32.dll'       = '2ae2472a335b400bbc0d16b99981feacb3a7653eb4add6f694ac0e6d6351bbb3'
  'libgallium_wgl.dll' = '8f6a0670aaf73604ea0ad8241af583a4ebc21d8a0c112102fafe2bf7695ef6c4'
}

function Sha256([string]$Path) {
  if (-not (Test-Path -LiteralPath $Path)) { return '' }
  return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Fetch([string]$Url, [string]$Path, [string]$Sha) {
  if ((Sha256 $Path) -eq $Sha) { return }
  Write-Host "mesa: downloading $Url"
  cmd /c "curl.exe -fsSL --retry 3 -o `"$Path.partial`" `"$Url`" 2>&1" | Write-Host
  if ($LASTEXITCODE -ne 0) { throw "download of $Url failed (curl rc=$LASTEXITCODE)" }
  $got = Sha256 "$Path.partial"
  if ($got -ne $Sha) {
    Remove-Item -Force "$Path.partial"
    throw "$Url has SHA-256 $got, expected $Sha"
  }
  Move-Item -Force "$Path.partial" $Path
}

try {
  $dir = Join-Path $Cache "mesa-$MesaVersion"
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  $cached = $true
  foreach ($dll in $Dlls.Keys) {
    if ((Sha256 (Join-Path $dir $dll)) -ne $Dlls[$dll]) { $cached = $false }
  }
  if (-not $cached) {
    $sevenZip = Join-Path $dir '7zr.exe'
    $archive = Join-Path $dir "mesa3d-$MesaVersion-release-msvc.7z"
    Fetch $SevenZipUrl $sevenZip $SevenZipSha
    Fetch $MesaUrl $archive $MesaSha
    $unpack = Join-Path $dir 'unpack'
    if (Test-Path $unpack) { Remove-Item -Recurse -Force $unpack }
    $names = ($Dlls.Keys | ForEach-Object { "x64\$_" }) -join ' '
    cmd /c "`"$sevenZip`" e -y -bd `"-o$unpack`" `"$archive`" $names 2>&1" | Select-Object -Last 3 | Write-Host
    if ($LASTEXITCODE -ne 0) { throw "7zr could not unpack $archive (rc=$LASTEXITCODE)" }
    foreach ($dll in $Dlls.Keys) {
      $got = Sha256 (Join-Path $unpack $dll)
      if ($got -ne $Dlls[$dll]) { throw "$dll of Mesa $MesaVersion has SHA-256 $got, expected $($Dlls[$dll])" }
      Move-Item -Force (Join-Path $unpack $dll) (Join-Path $dir $dll)
    }
    Remove-Item -Recurse -Force $unpack
    Remove-Item -Force $archive
  }
  foreach ($target in $Dest) {
    New-Item -ItemType Directory -Force -Path $target | Out-Null
    foreach ($dll in $Dlls.Keys) {
      $to = Join-Path $target $dll
      if ((Sha256 $to) -ne $Dlls[$dll]) { Copy-Item -Force (Join-Path $dir $dll) $to }
    }
  }
  Write-Host "mesa: Mesa $MesaVersion opengl32.dll and libgallium_wgl.dll in $($Dest -join ', ')"
} catch {
  Write-Host "mesa: $($_.Exception.Message)"
  exit 1
}
