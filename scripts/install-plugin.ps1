#Requires -Version 7.0
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$RepoRoot = Split-Path -Parent $PSScriptRoot
$PluginSrc = Join-Path $RepoRoot 'plugin'
$PluginDest = Join-Path $env:USERPROFILE '.gemini\config\plugins\engram'
$McpBinarySrc = Join-Path $RepoRoot 'target\release\engram-mcp.exe'
$McpBinaryDest = Join-Path $PluginDest 'bin\engram-mcp.exe'

if (-not (Test-Path $McpBinarySrc)) {
  Write-Host 'Building release Engram MCP server binary...'
  Push-Location $RepoRoot
  try {
    cargo build --release --offline -p engram-mcp
  } finally {
    Pop-Location
  }
}

New-Item -ItemType Directory -Force -Path $PluginDest | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $PluginDest 'bin') | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $PluginDest 'assets') | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $PluginDest 'skills\engram') | Out-Null

Copy-Item -Force (Join-Path $PluginSrc 'plugin.json') (Join-Path $PluginDest 'plugin.json')
Copy-Item -Force (Join-Path $PluginSrc 'README.md') (Join-Path $PluginDest 'README.md')
Copy-Item -Force (Join-Path $PluginSrc 'assets\logo.svg') (Join-Path $PluginDest 'assets\logo.svg')
Copy-Item -Force (Join-Path $PluginSrc 'skills\engram\SKILL.md') (Join-Path $PluginDest 'skills\engram\SKILL.md')
Copy-Item -Force $McpBinarySrc $McpBinaryDest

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
