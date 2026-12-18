# Keep only the artifacts of the latest release build in target\release\build.
# Run right after a successful `cargo build --release ...` with the SAME arguments:
#   powershell -NoProfile -File packaging\windows\prune-target.ps1 -CargoArgs "-p osiris -p osiris-grammars --features osiris/split-grammars"
# Cargo replays the (fresh, no-op) build and reports every artifact it uses; any
# per-crate hash directory not referenced is a leftover from an older build.
param(
    [string]$CargoArgs = "-p osiris -p osiris-grammars --features osiris/split-grammars",
    [switch]$DryRun
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$buildDir = Join-Path $root "target\release\build"
if (-not (Test-Path $buildDir)) { Write-Host "No $buildDir"; exit 0 }

Push-Location $root
try {
    $json = cmd /c "cargo build --release --message-format=json $CargoArgs 2>nul"
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed; not pruning" }
} finally { Pop-Location }

$prefix = ($buildDir.TrimEnd('\') + '\').ToLowerInvariant()
$keep = New-Object 'System.Collections.Generic.HashSet[string]'
$uplifted = @()
foreach ($line in $json) {
    if (-not $line.StartsWith('{')) { continue }
    $msg = $line | ConvertFrom-Json
    $paths = @()
    if ($msg.filenames) { $paths += $msg.filenames }
    if ($msg.executable) { $paths += $msg.executable }
    if ($msg.out_dir) { $paths += $msg.out_dir }
    $inBuild = $false
    foreach ($p in $paths) {
        $full = ([IO.Path]::GetFullPath($p)).ToLowerInvariant()
        if ($full.StartsWith($prefix)) {
            $parts = $full.Substring($prefix.Length).Split('\')
            if ($parts.Count -ge 2) { [void]$keep.Add("$($parts[0])\$($parts[1])"); $inBuild = $true }
        }
    }
    # Final exe/dll units are uplifted to target\release, so Cargo never names
    # their own build dir (fingerprints, objects). Remember the package so its
    # newest hash dir is kept below.
    if ($msg.reason -eq 'compiler-artifact' -and $paths.Count -gt 0 -and -not $inBuild) {
        $spec = ($msg.package_id -split '#')[-1]
        if ($spec -match '^(.+)@') { $pkg = $Matches[1] }
        else { $pkg = (($msg.package_id -split '#')[0] -split '/')[-1] }
        $uplifted += ,$pkg.ToLowerInvariant()
    }
}
foreach ($pkg in ($uplifted | Sort-Object -Unique)) {
    $dir = Join-Path $buildDir $pkg
    if (-not (Test-Path $dir)) { continue }
    $newest = Get-ChildItem $dir -Directory |
        Where-Object { -not $keep.Contains("$pkg\$($_.Name)".ToLowerInvariant()) } |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($newest) { [void]$keep.Add("$pkg\$($newest.Name)".ToLowerInvariant()) }
}
if ($keep.Count -eq 0) { throw "cargo reported no artifacts; refusing to prune" }

$freed = 0L; $removed = 0
foreach ($crate in Get-ChildItem $buildDir -Directory) {
    foreach ($hash in Get-ChildItem $crate.FullName -Directory) {
        $key = "$($crate.Name)\$($hash.Name)".ToLowerInvariant()
        if ($keep.Contains($key)) { continue }
        $size = (Get-ChildItem $hash.FullName -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
        $freed += $size; $removed++
        if (-not $DryRun) {
            $resolved = (Resolve-Path -LiteralPath $hash.FullName).ProviderPath
            if (-not $resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -or
                $hash.Name -notmatch '^[0-9a-f]{16}$' -or
                (($crate.Attributes -bor $hash.Attributes) -band [IO.FileAttributes]::ReparsePoint) -or
                (Get-ChildItem -LiteralPath $resolved -Force -Recurse -Attributes ReparsePoint | Select-Object -First 1)) {
                throw "Refusing to prune unexpected build path $resolved"
            }
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
    if (-not $DryRun -and -not (Get-ChildItem $crate.FullName -Force)) { Remove-Item $crate.FullName -Force }
}
"kept {0} unit dirs, removed {1} stale dirs, freed {2:N2} GB" -f $keep.Count, $removed, ($freed / 1GB)
