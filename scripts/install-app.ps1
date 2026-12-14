#Requires -Version 7.0
param(
  [switch]$SkipBuild,
  [switch]$NoStartup,
  [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$RepoRoot = Split-Path -Parent $PSScriptRoot
$InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\Engram'
$ExeSrc = Join-Path $RepoRoot 'target\release\engram.exe'
$ExeDest = Join-Path $InstallDir 'engram.exe'
$ExeNew = Join-Path $InstallDir 'engram.new.exe'
$IconSrc = Join-Path $RepoRoot 'src-tauri\icons\icon.ico'
$StartMenuDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$ShortcutPath = Join-Path $StartMenuDir 'Engram.lnk'
$AppPathsKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\engram.exe'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$RunValueName = 'Engram'

function Invoke-ShellIconRefresh {
  if (-not ('EngramShellNotify' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class EngramShellNotify {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(int wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
'@
  }
  [EngramShellNotify]::SHChangeNotify(0x08000000, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero)
}

if ($Uninstall) {
  if (Test-Path $RunKey) {
    Remove-ItemProperty -LiteralPath $RunKey -Name $RunValueName -ErrorAction SilentlyContinue
  }
  if (Test-Path $AppPathsKey) {
    Remove-Item -LiteralPath $AppPathsKey -Recurse -Force -ErrorAction SilentlyContinue
  }
  if (Test-Path $ShortcutPath) {
    Remove-Item -LiteralPath $ShortcutPath -Force -ErrorAction SilentlyContinue
  }
  if (Test-Path $InstallDir) {
    try {
      Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction Stop
    } catch {
      Write-Warning "Could not fully remove $InstallDir (quit Engram from the system tray and retry): $($_.Exception.Message)"
    }
  }
  Invoke-ShellIconRefresh
  Write-Host 'Uninstalled Engram startup entry, App Paths registration, and Start Menu shortcut.'
  exit 0
}

if (-not $SkipBuild -or -not (Test-Path $ExeSrc)) {
  Write-Host 'Building Engram frontend and standalone release binary (custom-protocol)...'
  Push-Location $RepoRoot
  try {
    npm run build

    # Clean stale parked target binaries or park locked target\release\engram.exe before rebuilding
    Get-ChildItem -Path (Join-Path $RepoRoot 'target\release') -Filter 'engram.prev-*.exe' -ErrorAction SilentlyContinue | ForEach-Object {
      try { Remove-Item -Force -LiteralPath $_.FullName -ErrorAction Stop } catch {}
    }
    if (Test-Path $ExeSrc) {
      try {
        $fs = [System.IO.File]::Open($ExeSrc, 'Open', 'ReadWrite', 'None')
        $fs.Dispose()
      } catch {
        $ts = Get-Date -Format 'HHmmss'
        $parkedTarget = Join-Path $RepoRoot "target\release\engram.prev-$ts.exe"
        Move-Item -Force -LiteralPath $ExeSrc -Destination $parkedTarget
        Write-Host "Parked running target binary at $parkedTarget before rebuild."
      }
    }

    cargo build --release --offline -p engram-app --features custom-protocol
  } finally {
    Pop-Location
  }
}

if (-not (Test-Path $ExeSrc)) {
  throw "Release binary not found: $ExeSrc"
}

# Verify embedded dist/ assets exist in the compiled standalone binary
$distAssets = @(Get-ChildItem -Path (Join-Path $RepoRoot 'dist\assets') -File -ErrorAction Stop)
$expectedMarkers = @('index.html') + ($distAssets | ForEach-Object { "assets/$($_.Name)" })
$exeBytes = [System.IO.File]::ReadAllBytes($ExeSrc)
$exeLatin1 = [System.Text.Encoding]::Latin1.GetString($exeBytes)
foreach ($marker in $expectedMarkers) {
  if ($exeLatin1.IndexOf($marker, [System.StringComparison]::Ordinal) -lt 0) {
    throw "Embedded dist asset marker '$marker' missing from $ExeSrc (was --features custom-protocol omitted?)."
  }
}
Write-Host ("Verified embedded dist assets in release binary: " + ($expectedMarkers -join ', '))

# Extract compile-time embedded desktop SOURCE_HASH marker directly from the verified release binary
$sourceHashMatch = [regex]::Match($exeLatin1, 'CONNECTOME_SOURCE_HASH=engram-desktop:([0-9a-f]{64})')
if (-not $sourceHashMatch.Success) {
  throw "Embedded CONNECTOME_SOURCE_HASH=engram-desktop:<sha256> marker missing from $ExeSrc."
}
$desktopSourceHash = $sourceHashMatch.Groups[1].Value
$exeSha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $ExeSrc).Hash.ToLowerInvariant()
Write-Host "Verified embedded desktop source_hash: $($desktopSourceHash.Substring(0, 12)) ($desktopSourceHash)"

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

# Clean up any unlocked parked binaries before staging
foreach ($pattern in @('engram.prev-*.exe', 'engram.old.*.exe', 'engram.new.exe')) {
  Get-ChildItem -Path $InstallDir -Filter $pattern -ErrorAction SilentlyContinue | ForEach-Object {
    try { Remove-Item -Force -LiteralPath $_.FullName -ErrorAction Stop } catch {}
  }
}

# Lock-safe atomic binary swap: stage .new.exe -> park existing as .old.<epoch>.exe -> move .new.exe in
Copy-Item -Force -LiteralPath $ExeSrc -Destination $ExeNew
$parkedOld = $null
if (Test-Path -LiteralPath $ExeDest) {
  $epoch = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
  $parkedOld = Join-Path $InstallDir "engram.old.$epoch.exe"
  Move-Item -Force -LiteralPath $ExeDest -Destination $parkedOld
}
try {
  Move-Item -Force -LiteralPath $ExeNew -Destination $ExeDest
} catch {
  if ($parkedOld -and (Test-Path -LiteralPath $parkedOld)) {
    Move-Item -Force -LiteralPath $parkedOld -Destination $ExeDest -ErrorAction SilentlyContinue
  }
  throw
}

if ($parkedOld -and (Test-Path $parkedOld)) {
  try {
    Remove-Item -Force -LiteralPath $parkedOld -ErrorAction Stop
  } catch {
    Write-Host "Parked running binary at $parkedOld (will be cleaned on next install)."
  }
}

# Atomically write engram.buildinfo.json sidecar alongside engram.exe for O(1) Connectome freshness checks
$buildInfoPath = Join-Path $InstallDir 'engram.buildinfo.json'
$buildInfoTmp = Join-Path $InstallDir "engram.buildinfo.$PID.tmp"
$cargoVersion = '1.0.0'
$cargoTomlPath = Join-Path $RepoRoot 'Cargo.toml'
if (Test-Path -LiteralPath $cargoTomlPath) {
  $verMatch = [regex]::Match((Get-Content -Raw -LiteralPath $cargoTomlPath), '(?m)^\s*version\s*=\s*"([^"]+)"')
  if ($verMatch.Success) { $cargoVersion = $verMatch.Groups[1].Value }
}
$buildInfoJson = ([ordered]@{
  schema_version = 1
  binary         = 'engram.exe'
  version        = $cargoVersion
  source_hash    = $desktopSourceHash
  exe_sha256     = $exeSha256
  installed_utc  = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
} | ConvertTo-Json -Depth 3) + "`n"
[System.IO.File]::WriteAllText($buildInfoTmp, $buildInfoJson, [System.Text.UTF8Encoding]::new($false))
Move-Item -Force -LiteralPath $buildInfoTmp -Destination $buildInfoPath
Write-Host "Wrote build-parity sidecar: $buildInfoPath"

# Install content-hashed .ico to bypass stale Windows IconCache entries
$iconHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $IconSrc).Hash.Substring(0, 8).ToLowerInvariant()
$iconDest = Join-Path $InstallDir "engram-$iconHash.ico"
Copy-Item -Force -LiteralPath $IconSrc -Destination $iconDest
Get-ChildItem -Path $InstallDir -Filter 'engram-*.ico' -ErrorAction SilentlyContinue |
  Where-Object { $_.FullName -ne $iconDest } |
  ForEach-Object { Remove-Item -Force -LiteralPath $_.FullName -ErrorAction SilentlyContinue }

# Create Start Menu shortcut
New-Item -ItemType Directory -Force -Path $StartMenuDir | Out-Null
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($ShortcutPath)
$shortcut.TargetPath = $ExeDest
$shortcut.WorkingDirectory = $InstallDir
$shortcut.Description = 'Engram — Local Working-Memory Scratchpad'
$shortcut.IconLocation = "$iconDest,0"
$shortcut.Save()

# Register per-user App Paths so Win+R -> "engram" works immediately
New-Item -Path $AppPathsKey -Force | Out-Null
Set-ItemProperty -LiteralPath $AppPathsKey -Name '(Default)' -Value $ExeDest
Set-ItemProperty -LiteralPath $AppPathsKey -Name 'Path' -Value $InstallDir

# Register Windows Startup entry launching silently to system tray
if (-not $NoStartup) {
  New-Item -Path $RunKey -Force | Out-Null
  $startupCmd = "`"$ExeDest`" --hidden"
  Set-ItemProperty -LiteralPath $RunKey -Name $RunValueName -Value $startupCmd
  Write-Host "Registered Windows startup: $RunKey\$RunValueName = $startupCmd"
}

Invoke-ShellIconRefresh

Write-Host "Installed Engram desktop app to: $ExeDest"
Write-Host "Start Menu shortcut: $ShortcutPath"
Write-Host "App Paths registered: $AppPathsKey (Win+R -> engram)"
