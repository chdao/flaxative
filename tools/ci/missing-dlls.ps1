# Names the DLLs a Windows executable imports that the machine cannot load.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\ci\missing-dlls.ps1 <cargo-log>
#
# `cargo test` reports a test binary that dies in the loader only as
# "exit code: 0xc0000135, STATUS_DLL_NOT_FOUND", without the DLL's name, and there is no shell
# on the Windows runner. CI runs this after a failed job: it takes every executable the cargo
# log blames for that exit code, reads its PE import tables (following the imports of the DLLs
# it finds), and prints the ones that resolve neither as a file (the executable's directory,
# System32, the Windows directory, PATH) nor through the loader (LoadLibraryEx, which also
# answers for API sets). Windows PowerShell 5.1; ASCII only; never fails the job.

param([Parameter(Mandatory = $true)][string]$CargoLog)

$ErrorActionPreference = 'Continue'

function Read-PeImports([string]$Path) {
  # Returns @{ Static = [string[]]; Delay = [string[]] }, or $null if $Path is not a PE file.
  try { $b = [IO.File]::ReadAllBytes($Path) } catch { return $null }
  if ($b.Length -lt 0x40 -or $b[0] -ne 0x4D -or $b[1] -ne 0x5A) { return $null }
  $pe = [BitConverter]::ToInt32($b, 0x3C)
  if ($pe -le 0 -or $pe + 24 -gt $b.Length -or [BitConverter]::ToUInt32($b, $pe) -ne 0x4550) { return $null }
  $sectionCount = [BitConverter]::ToUInt16($b, $pe + 6)
  $optSize = [BitConverter]::ToUInt16($b, $pe + 20)
  $opt = $pe + 24
  $magic = [BitConverter]::ToUInt16($b, $opt)
  $dirs = $opt + 96
  $imageBase = [uint64][BitConverter]::ToUInt32($b, $opt + 28)
  if ($magic -eq 0x20B) {
    $dirs = $opt + 112
    $imageBase = [BitConverter]::ToUInt64($b, $opt + 24)
  }
  $sections = @()
  $at = $opt + $optSize
  for ($i = 0; $i -lt $sectionCount; $i++) {
    $s = $at + 40 * $i
    $sections += , @(
      [BitConverter]::ToUInt32($b, $s + 12), # virtual address
      [Math]::Max([BitConverter]::ToUInt32($b, $s + 8), [BitConverter]::ToUInt32($b, $s + 16)),
      [BitConverter]::ToUInt32($b, $s + 20)  # file offset
    )
  }
  $offset = {
    param([uint32]$rva)
    foreach ($s in $sections) {
      if ($rva -ge $s[0] -and $rva -lt $s[0] + $s[1]) { return [int]($rva - $s[0] + $s[2]) }
    }
    return -1
  }
  $name = {
    param([uint32]$rva)
    $o = & $offset $rva
    if ($o -lt 0) { return $null }
    $end = $o
    while ($end -lt $b.Length -and $b[$end] -ne 0) { $end++ }
    return [Text.Encoding]::ASCII.GetString($b, $o, $end - $o)
  }
  $static = @()
  $delay = @()
  $importRva = [BitConverter]::ToUInt32($b, $dirs + 8)       # directory 1: imports
  if ($importRva -ne 0) {
    $o = & $offset $importRva
    while ($o -ge 0 -and $o + 20 -le $b.Length) {
      $nameRva = [BitConverter]::ToUInt32($b, $o + 12)
      if ($nameRva -eq 0) { break }
      $n = & $name $nameRva
      if ($n) { $static += $n }
      $o += 20
    }
  }
  $delayRva = [BitConverter]::ToUInt32($b, $dirs + 8 * 13)   # directory 13: delay imports
  if ($delayRva -ne 0) {
    $o = & $offset $delayRva
    while ($o -ge 0 -and $o + 32 -le $b.Length) {
      $attributes = [BitConverter]::ToUInt32($b, $o)
      $nameRva = [BitConverter]::ToUInt32($b, $o + 4)
      if ($nameRva -eq 0) { break }
      if (($attributes -band 1) -eq 0) { $nameRva = [uint32]([uint64]$nameRva - $imageBase) }
      $n = & $name $nameRva
      if ($n) { $delay += $n }
      $o += 32
    }
  }
  return @{ Static = $static; Delay = $delay }
}

function Find-Dll([string]$Name, [string]$ExeDir) {
  $dirs = @($ExeDir, "$env:SystemRoot\System32", "$env:SystemRoot") + ($env:PATH -split ';')
  foreach ($d in $dirs) {
    if (-not $d) { continue }
    $p = Join-Path $d $Name
    if (Test-Path -LiteralPath $p -PathType Leaf) { return $p }
  }
  return $null
}

$loader = $false
try {
  Add-Type -Namespace FluxerCi -Name Loader -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern IntPtr LoadLibraryExW(string name, IntPtr file, uint flags);
[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern bool SetDllDirectoryW(string dir);
'@
  $loader = $true
} catch {
  "missing-dlls: LoadLibraryEx is unavailable ($($_.Exception.Message)); file lookup only"
}

function Test-Load([string]$Name) {
  # 0 if the loader can map $Name with all of its own imports, else the Win32 error
  # (126 = module not found, i.e. the DLL or one of its dependencies), or -1 if unknown.
  if (-not $loader) { return -1 }
  try {
    $h = [FluxerCi.Loader]::LoadLibraryExW($Name, [IntPtr]::Zero, 0)
    if ($h -ne [IntPtr]::Zero) { return 0 }
    return [Runtime.InteropServices.Marshal]::GetLastWin32Error()
  } catch { return -1 }
}

function Report-Exe([string]$Exe) {
  "missing-dlls: $Exe"
  if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) { "  (the file is gone)"; return }
  $exeDir = Split-Path $Exe -Parent
  if ($loader) { try { [void][FluxerCi.Loader]::SetDllDirectoryW($exeDir) } catch { } }
  $root = Read-PeImports $Exe
  if (-not $root) { "  (not a PE file)"; return }
  "  imports: $(($root.Static | Sort-Object) -join ', ')"
  if ($root.Delay.Count) { "  delay-loaded (cannot cause 0xc0000135 at start): $(($root.Delay | Sort-Object) -join ', ')" }

  # Breadth-first over the static imports; each DLL is looked at once.
  $seen = @{}
  $queue = New-Object System.Collections.Queue
  foreach ($n in $root.Static) { $queue.Enqueue(@($n, (Split-Path $Exe -Leaf))) }
  $missing = 0
  while ($queue.Count) {
    $item = $queue.Dequeue()
    $n = $item[0]
    $key = $n.ToLowerInvariant()
    if ($seen.ContainsKey($key)) { continue }
    $seen[$key] = $true
    $apiSet = $key.StartsWith('api-ms-') -or $key.StartsWith('ext-ms-')
    $file = $null
    if (-not $apiSet) { $file = Find-Dll $n $exeDir }
    $load = Test-Load $n
    if ($file) {
      if ($load -gt 0) { "  FOUND BUT DOES NOT LOAD: $n ($file), imported by $($item[1]), LoadLibraryEx error $load" ; $missing++ }
      $imports = Read-PeImports $file
      if ($imports) { foreach ($c in $imports.Static) { $queue.Enqueue(@($c, $n)) } }
    } elseif ($load -eq 0) {
      continue  # an API set, or a DLL the loader finds somewhere this script did not look
    } elseif ($apiSet -and $load -lt 0) {
      continue  # cannot tell without the loader
    } else {
      "  MISSING: $n, imported by $($item[1]) (no such file; LoadLibraryEx error $load)"
      $missing++
    }
  }
  if ($missing -eq 0) { "  every statically imported DLL resolves ($($seen.Count) checked); the cause is elsewhere" }
}

try {
  $os = Get-CimInstance Win32_OperatingSystem
  $cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
  "missing-dlls: $($os.Caption) $($os.Version) (build $($os.BuildNumber), $($cv.InstallationType), $($os.OSArchitecture))"
} catch { "missing-dlls: Windows edition unknown ($($_.Exception.Message))" }

$exes = @()
if (Test-Path -LiteralPath $CargoLog) {
  foreach ($line in Get-Content -LiteralPath $CargoLog) {
    if ($line -match '`([^`]+\.exe)[^`]*`.*0xc0000135') { $exes += $Matches[1] }
  }
}
$exes = @($exes | Select-Object -Unique)
if ($exes.Count -eq 0) { "missing-dlls: no executable in $CargoLog exited with 0xc0000135 (STATUS_DLL_NOT_FOUND)" }
foreach ($exe in $exes) {
  try { Report-Exe $exe } catch { "missing-dlls: ${exe}: $($_.Exception.Message)" }
}
exit 0
