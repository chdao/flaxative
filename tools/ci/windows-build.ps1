# Dot-sourced by every step of the Windows jobs (ci.yaml, release.yaml, preview.yaml) that runs
# cargo (#1532):
#
#     function Log { ... }            # the step's own logger, defined first
#     . tools\ci\windows-build.ps1
#     Enter-BuildLock                 # held until this step's PowerShell exits
#     ... (ci.yaml prunes the target dirs here, under the lock)
#     Enter-StableSource              # cwd = R:\fcargo\src\fluxer-native, a junction to this job's checkout
#     Invoke-Stamper                  # tools/ci/stable_mtimes.rs for that path
#     cmd /c "cargo ..."
#
# Why a fixed path: the host runner checks every job out into a new directory
# (R:\rh\.cache\act\<hash>\hostexecutor). Test binaries bake their source path in at compile time
# (env!("CARGO_MANIFEST_DIR") and paths built from it) and read fixtures from it at run time, so a
# test binary that cargo rightly reuses (its sources did not change) looked for its fixtures in
# the previous job's deleted checkout (runs 577, 578: "The system cannot find the path
# specified"). With cargo always run from the same path, every baked path names the current
# checkout. A junction keeps the checkout itself where the runner puts it (dist\, the logs).
#
# Cargo uses the working directory as it is given and does not resolve junctions (it never
# canonicalises the workspace path, which on Windows would give \\?\ paths). That is checked,
# not assumed: Enter-StableSource asks `cargo metadata` for the workspace root and fails if it is
# not the fixed path, and Invoke-Stamper hands the stamper cargo's own view of the path, so that
# stamps recorded under another path are dropped (a full rebuild of the path crates) rather than
# reused.
#
# The lock (an exclusive open of R:\fcargo\fluxer-native.lock, released by Windows when the
# step's process exits, also when it is killed) covers the junction, the stamps and the target
# dirs, so two jobs on one runner never build through each other's junction. A junction left by
# a crashed job is replaced; a real directory at the fixed path is never removed.

$script:FcargoRoot = Join-Path (Split-Path -Qualifier $env:CARGO_TARGET_DIR) '\fcargo'
$script:StableSource = Join-Path $script:FcargoRoot 'src\fluxer-native'

function Enter-BuildLock {
    New-Item -ItemType Directory -Force -Path $script:FcargoRoot | Out-Null
    $path = Join-Path $script:FcargoRoot 'fluxer-native.lock'
    $deadline = (Get-Date).AddHours(2)
    $said = $false
    while ($true) {
        try {
            $global:FluxerBuildLock = [System.IO.File]::Open($path, 'OpenOrCreate', 'ReadWrite', 'None')
            break
        } catch [System.IO.IOException] {
            if (-not $said) { "lock: another job holds $path; waiting" | Log; $said = $true }
            if ((Get-Date) -gt $deadline) { throw "lock: $path still held after 2 hours" }
            Start-Sleep -Seconds 10
        }
    }
    "lock: holding $path" | Log
}

function Enter-StableSource {
    if (-not $global:FluxerBuildLock) { throw "Enter-StableSource needs Enter-BuildLock first" }
    $fixed = $script:StableSource
    New-Item -ItemType Directory -Force -Path (Split-Path $fixed -Parent) | Out-Null
    if (Test-Path -LiteralPath $fixed) {
        $item = Get-Item -LiteralPath $fixed -Force
        if (-not ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
            throw "$fixed exists and is not a junction; it is left alone, remove it by hand"
        }
        # rmdir without /s removes the junction itself, never what it points to.
        cmd /c "rmdir `"$fixed`" 2>&1" | Log
        if (Test-Path -LiteralPath $fixed) { throw "could not remove the old junction $fixed" }
    }
    cmd /c "mklink /J `"$fixed`" `"$($env:GITHUB_WORKSPACE)`" 2>&1" | Log
    if ($LASTEXITCODE -ne 0) { throw "mklink /J $fixed failed" }
    Set-Location -LiteralPath $fixed
    [System.Environment]::CurrentDirectory = $fixed

    # Cargo's own view of the workspace root: what CARGO_MANIFEST_DIR is built from.
    $json = cmd /c "cargo metadata --no-deps --format-version 1 --locked 2>NUL" | Out-String
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed in $fixed" }
    $root = ($json | ConvertFrom-Json).workspace_root
    "source: cargo sees the workspace at $root (checkout $($env:GITHUB_WORKSPACE))" | Log
    if ($root.TrimEnd('\') -ne $fixed.TrimEnd('\')) {
        throw "cargo resolved the junction: its workspace root is $root, not $fixed; test binaries would bake a per-job path"
    }
    $global:FluxerCargoRoot = $root
}

function Invoke-Stamper {
    if (-not $global:FluxerCargoRoot) { throw "Invoke-Stamper needs Enter-StableSource first" }
    $stamper = Join-Path $env:GITHUB_WORKSPACE '_tools\stable-mtimes.exe'
    if (-not (Test-Path $stamper)) {
        New-Item -ItemType Directory -Force -Path (Split-Path $stamper -Parent) | Out-Null
        cmd /c "rustc --edition 2021 -O tools\ci\stable_mtimes.rs -o `"$stamper`" 2>&1" | Log
        if ($LASTEXITCODE -ne 0) { throw "the file-time stamper does not build" }
    }
    # The commit apps/flaxative/build.rs bakes in (ci.yaml's Linux "Build the file-time stamper"
    # says why it is set).
    $env:FLUXER_GIT_SHA = (cmd /c "git rev-parse --short=12 HEAD").Trim()
    cmd /c "`"$stamper`" `"$($global:FluxerCargoRoot)`" `"$($env:CARGO_TARGET_DIR)\ci-mtimes.stamps`" 2>&1" | Log
    if ($LASTEXITCODE -ne 0) { throw "the file-time stamper failed" }

    # clippy.toml at a fixed, real path (#1532). Clippy canonicalises the path of the clippy.toml
    # it finds, which resolves the junction to this job's checkout, and records that path in the
    # dep-info of every Check unit: the next job's checkout has another path, the recorded file
    # is "missing", and clippy re-checked the whole workspace on every run. A copy outside the
    # junction, rewritten only when its contents change (so its time stays older than the units
    # checked against it), keeps them fresh; CLIPPY_CONF_DIR points clippy at it.
    $confDir = Join-Path $script:FcargoRoot 'clippy-conf'
    New-Item -ItemType Directory -Force -Path $confDir | Out-Null
    $source = Join-Path $global:FluxerCargoRoot 'clippy.toml'
    $copy = Join-Path $confDir 'clippy.toml'
    $same = (Test-Path -LiteralPath $copy) -and
        ((Get-FileHash -LiteralPath $copy).Hash -eq (Get-FileHash -LiteralPath $source).Hash)
    if (-not $same) {
        Copy-Item -LiteralPath $source -Destination $copy -Force
        "clippy: clippy.toml changed; copied to $copy" | Log
    }
    $env:CLIPPY_CONF_DIR = $confDir
}
