#Requires -Version 7.0
param(
  [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$RepoRoot = Split-Path -Parent $PSScriptRoot
$PluginSrc = Join-Path $RepoRoot 'plugin'
$PluginDest = Join-Path $env:USERPROFILE '.gemini\config\plugins\engram'
$BinDir = Join-Path $PluginDest 'bin'
$McpBinarySrc = Join-Path $RepoRoot 'target\release\engram-mcp.exe'
$McpBinaryDest = Join-Path $BinDir 'engram-mcp.exe'
$McpBinaryNew = Join-Path $BinDir 'engram-mcp.new.exe'

if (-not $SkipBuild -or -not (Test-Path $McpBinarySrc)) {
  Push-Location $RepoRoot
  try {
    # Ensure single-file MCP App HTML asset (embedded via include_str!) is fresh before cargo build.
    $McpAppHtml = Join-Path $RepoRoot 'crates\engram-mcp\assets\whispers.html'
    $McpAppSrcDir = Join-Path $RepoRoot 'src\mcp-app'
    $McpAppConfig = Join-Path $RepoRoot 'vite.mcp-app.config.ts'
    if (Test-Path -LiteralPath $McpAppSrcDir -PathType Container) {
      $needUiBuild = -not (Test-Path -LiteralPath $McpAppHtml -PathType Leaf)
      if (-not $needUiBuild) {
        $htmlMtime = (Get-Item -LiteralPath $McpAppHtml).LastWriteTimeUtc
        $uiInputs = @(Get-ChildItem -LiteralPath $McpAppSrcDir -Recurse -File -ErrorAction SilentlyContinue)
        foreach ($extra in @($McpAppConfig, (Join-Path $RepoRoot 'package.json'))) {
          if (Test-Path -LiteralPath $extra -PathType Leaf) {
            $uiInputs += Get-Item -LiteralPath $extra
          }
        }
        foreach ($uf in $uiInputs) {
          if ($uf.LastWriteTimeUtc -gt $htmlMtime) {
            $needUiBuild = $true
            break
          }
        }
      }
      if ($needUiBuild) {
        Write-Host 'Building Engram Live MCP App single-file bundle...'
        npm run build:mcp-app
      }
    }
    Write-Host 'Building release Engram MCP server binary...'
    cargo build --release --bin engram-mcp
  } finally {
    Pop-Location
  }
}

New-Item -ItemType Directory -Force -Path $PluginDest | Out-Null
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $PluginDest 'assets') | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $PluginDest 'skills\engram') | Out-Null

# Clean up any previously parked/unheld binaries before staging
foreach ($pattern in @('engram-mcp.prev-*.exe', 'engram-mcp.old.*.exe', 'engram-mcp.new.exe')) {
  Get-ChildItem -Path $BinDir -Filter $pattern -ErrorAction SilentlyContinue | ForEach-Object {
    try {
      Remove-Item -Force -Path $_.FullName -ErrorAction Stop
    } catch {
      # Still held open by a live MCP host process; will be cleaned on a subsequent install
    }
  }
}

Copy-Item -Force (Join-Path $PluginSrc 'plugin.json') (Join-Path $PluginDest 'plugin.json')
Copy-Item -Force (Join-Path $PluginSrc 'README.md') (Join-Path $PluginDest 'README.md')
Copy-Item -Force (Join-Path $PluginSrc 'assets\logo.svg') (Join-Path $PluginDest 'assets\logo.svg')
Copy-Item -Force (Join-Path $PluginSrc 'skills\engram\SKILL.md') (Join-Path $PluginDest 'skills\engram\SKILL.md')

# Lock-safe atomic binary swap: stage .new.exe -> park locked target as .old.<epoch>.exe -> swap .new.exe in
Copy-Item -Force -LiteralPath $McpBinarySrc -Destination $McpBinaryNew
$parkedOld = $null
if (Test-Path -LiteralPath $McpBinaryDest) {
  $epoch = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
  $parkedOld = Join-Path $BinDir "engram-mcp.old.$epoch.exe"
  Move-Item -Force -LiteralPath $McpBinaryDest -Destination $parkedOld
}
try {
  Move-Item -Force -LiteralPath $McpBinaryNew -Destination $McpBinaryDest
} catch {
  if ($parkedOld -and (Test-Path -LiteralPath $parkedOld)) {
    Move-Item -Force -LiteralPath $parkedOld -Destination $McpBinaryDest -ErrorAction SilentlyContinue
  }
  throw
}

if ($parkedOld -and (Test-Path $parkedOld)) {
  try {
    Remove-Item -Force -Path $parkedOld -ErrorAction Stop
  } catch {
    Write-Host "Parked running binary at $parkedOld (will be cleaned on next install)."
  }
}

# Write mcp_config.json with resolved executable path (${PLUGIN_ROOT} is not expanded in "command")
$mcpConfig = @{
  mcpServers = @{
    'engram' = @{
      command = $McpBinaryDest
      args    = @()
    }
  }
} | ConvertTo-Json -Depth 4
Set-Content -Path (Join-Path $PluginDest 'mcp_config.json') -Value $mcpConfig -Encoding utf8NoBOM

if (Get-Command agy -ErrorAction SilentlyContinue) {
  agy plugin enable engram | Out-Null
}

Write-Host "Installed and enabled Engram plugin to: $PluginDest"
