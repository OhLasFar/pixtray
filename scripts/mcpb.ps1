# Build the MCP bundle (.mcpb) of a release: a zip with manifest.json,
# server/pixtray.exe and the icon. Clients that install bundles (Claude
# Desktop) and the MCP registry use it. The tool list comes from the
# schema snapshot, so it always matches the binary.
#
#   ./scripts/mcpb.ps1 -Exe target/release/pixtray.exe -Version 0.1.0 -Out dist/pixtray-mcp-v0.1.0-windows-x64.mcpb
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$stage = Join-Path ([IO.Path]::GetTempPath()) ("pixtray-mcpb-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path "$stage/server" | Out-Null
try {
    Copy-Item $Exe "$stage/server/pixtray.exe"
    Copy-Item "$root/docs/images/logo-512.png" "$stage/icon.png"
    Copy-Item "$root/LICENSE" "$stage/LICENSE"

    $snap = Get-Content -Raw "$root/crates/pixtray-mcp/tests/snapshots/tools.json" | ConvertFrom-Json
    $tools = @($snap.tools | ForEach-Object {
        # First sentence only: the full text is served by the server itself.
        $d = ($_.description -split '(?<=\.)\s')[0]
        [ordered]@{ name = $_.name; description = $d }
    })

    $manifest = [ordered]@{
        manifest_version = '0.3'
        name = 'pixtray'
        display_name = 'PixTray'
        version = $Version
        description = 'Windows screenshots for AI agents. Read-only: it sees, it never clicks or types.'
        long_description = "PixTray is a Windows tray app for screenshots. This bundle runs its MCP server: list windows, capture a screen, window, region or UI element, read text (local Windows OCR), wait until a page settles, diff captures, read the user's bundles and annotate captures back.`n`nNo tool clicks, types or runs anything. Agents are off by default: the first call starts PixTray if needed, then turn agents on in PixTray (tray menu or Settings > Agents). Password managers and the user's deny list are never shown, secrets are masked. No account, no telemetry."
        author = [ordered]@{ name = 'LasFar'; url = 'https://github.com/OhLasFar' }
        repository = [ordered]@{ type = 'git'; url = 'https://github.com/OhLasFar/pixtray' }
        homepage = 'https://github.com/OhLasFar/pixtray'
        documentation = 'https://github.com/OhLasFar/pixtray/blob/main/docs/reference/mcp-tools.md'
        support = 'https://github.com/OhLasFar/pixtray/issues'
        icon = 'icon.png'
        license = 'GPL-3.0-or-later'
        keywords = @('screenshot', 'screen', 'windows', 'ocr', 'capture', 'read-only')
        server = [ordered]@{
            type = 'binary'
            entry_point = 'server/pixtray.exe'
            mcp_config = [ordered]@{
                command = '${__dirname}/server/pixtray.exe'
                args = @('mcp')
                env = [ordered]@{}
            }
        }
        tools = $tools
        prompts_generated = $true
        compatibility = [ordered]@{ platforms = @('win32') }
    }
    $json = $manifest | ConvertTo-Json -Depth 8
    [IO.File]::WriteAllText("$stage/manifest.json", $json, [Text.UTF8Encoding]::new($false))

    $outFull = [IO.Path]::GetFullPath($Out)
    if (Test-Path $outFull) { Remove-Item $outFull }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($stage, $outFull, [IO.Compression.CompressionLevel]::Optimal, $false)
    "mcpb: $outFull ($($tools.Count) tools)"
}
finally {
    Remove-Item -Recurse -Force $stage
}
