# Writes the winget manifests (P1) for a published PixTray release into
# packaging/winget/manifests/o/OhLasFar/PixTray/<version>/, ready to submit
# to microsoft/winget-pkgs (for example with `wingetcreate submit <dir>`).
#
#   pwsh packaging/winget/new-manifest.ps1 -Version 0.1.0-beta.3
#
# Reads the installer checksum from the release's SHA256SUMS.txt.
param([Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = "Stop"
$tag = "v$Version"
$base = "https://github.com/OhLasFar/pixtray/releases/download/$tag"
$setup = "pixtray-setup-$tag.exe"
$sums = (Invoke-WebRequest "$base/SHA256SUMS.txt" -UseBasicParsing).Content
# GitHub serves it as a binary download: bytes, not a string.
if ($sums -is [byte[]]) { $sums = [Text.Encoding]::ASCII.GetString($sums) }
$line = ($sums -split "`n") | Where-Object { $_ -match "\s\*?$([regex]::Escape($setup))\s*$" } | Select-Object -First 1
if (-not $line) { throw "$setup is not in SHA256SUMS.txt of $tag" }
$sha = ($line -split '\s+')[0].ToUpper()
$dir = Join-Path $PSScriptRoot "manifests/o/OhLasFar/PixTray/$Version"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$id = "OhLasFar.PixTray"
$schema = "1.28.0"

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.version.$schema.schema.json
PackageIdentifier: $id
PackageVersion: $Version
DefaultLocale: en-US
ManifestType: version
ManifestVersion: $schema
"@ | Set-Content -Encoding utf8 (Join-Path $dir "$id.yaml")

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.installer.$schema.schema.json
PackageIdentifier: $id
PackageVersion: $Version
MinimumOSVersion: 10.0.19045.0
InstallerType: inno
Scope: user
InstallModes:
  - interactive
  - silent
UpgradeBehavior: install
Installers:
  - Architecture: x64
    InstallerUrl: $base/$setup
    InstallerSha256: $sha
ManifestType: installer
ManifestVersion: $schema
"@ | Set-Content -Encoding utf8 (Join-Path $dir "$id.installer.yaml")

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.defaultLocale.$schema.schema.json
PackageIdentifier: $id
PackageVersion: $Version
PackageLocale: en-US
Publisher: LasFar
PublisherUrl: https://github.com/OhLasFar
PublisherSupportUrl: https://github.com/OhLasFar/pixtray/issues
PackageName: PixTray
PackageUrl: https://github.com/OhLasFar/pixtray
License: GPL-3.0-or-later
LicenseUrl: https://github.com/OhLasFar/pixtray/blob/main/LICENSE
ShortDescription: Windows screenshots, GIFs and videos from the tray, with a local MCP server so AI agents can see the screen.
Description: |-
  PixTray captures regions, windows and screens (images, GIF, MP4), has an
  annotation studio, and runs a local MCP server (off by default) so AI
  agents can see the screen without ever clicking or typing.
Moniker: pixtray
Tags:
  - screenshot
  - screen-capture
  - gif
  - mcp
  - ai-agents
ReleaseNotesUrl: https://github.com/OhLasFar/pixtray/releases/tag/$tag
ManifestType: defaultLocale
ManifestVersion: $schema
"@ | Set-Content -Encoding utf8 (Join-Path $dir "$id.locale.en-US.yaml")

"winget manifests written to $dir"
