# Releasing PixTray

The release is built on GitHub, never on a laptop
(`.github/workflows/release.yml`, P5). A tag opens a **draft** release;
LasFar reads it and presses Publish. The auto-update only sees published
releases.

## Steps

1. On `main`, with CI green:
   - set the version in `Cargo.toml` (`workspace.package.version`) and
     run `cargo check` so `Cargo.lock` follows;
   - write `docs/release-notes/vX.Y.Z.md` (for people: what is new, how
     to install);
   - refresh the changelog: `git cliff --tag vX.Y.Z -o CHANGELOG.md`;
   - commit (`release: vX.Y.Z`), push, wait for CI.
2. Optional dry run: Actions > Release > Run workflow (dry run on). It
   builds every file below from `main` and uploads them as a workflow
   artifact, without a release.
3. Tag the green commit and push the tag:
   `git tag vX.Y.Z && git push origin vX.Y.Z`. A `-` in the tag
   (`v0.2.0-beta.1`) makes a pre-release.
4. The workflow runs `cargo-deny` (blocking), checks the tag matches
   `Cargo.toml` and that CI passed on the commit, builds, signs when the
   certificate secrets exist, packages, and opens the draft.
5. Open the draft on GitHub, read the notes, try the installer, then
   Publish.

## What a release contains

| File | What |
|---|---|
| `pixtray-setup-vX.Y.Z.exe` | Per-user installer (Inno Setup, P1) |
| `pixtray.exe` | Portable exe (also what the auto-update replaces) |
| `pixtray-vX.Y.Z-windows-x64.zip` | Portable zip: exe, LICENSE, README, SECURITY, CHANGELOG, NOTES, third-party licenses, OFL |
| `THIRD_PARTY_LICENSES.html` | Every crate in the binary and its license (`cargo about`, `about.toml`) |
| `pixtray-vX.Y.Z.cdx.json` | SBOM, CycloneDX 1.5 (`cargo cyclonedx`) |
| `pixtray-mcp-vX.Y.Z-windows-x64.mcpb` | MCP bundle for Claude Desktop and the MCP registry (`scripts/mcpb.ps1`: manifest, exe, icon; tools from the schema snapshot) |
| `pixtray-vX.Y.Z-linux-x64.tar.gz` | Linux x86_64 `pixtray` (MCP and X11 capture). Added by the Linux job after the draft exists. Not listed in `SHA256SUMS.txt`, so the Windows updater ignores it |
| `SHA256SUMS.txt` | SHA-256 of the Windows files above (read by the auto-update) |
| `SHA256SUMS.txt.sig` | Ed25519 signature of `SHA256SUMS.txt` by the release key; the auto-update refuses a release without a valid one |

The notes are `docs/release-notes/vX.Y.Z.md` followed by every commit
since the previous tag (`git cliff --latest`, `cliff.toml`).

## Licenses

`deny.toml` is the gate: only permissive licenses plus GPL-3.0-or-later
(PixTray itself), no AGPL (gifski, Cap), no bundled ffmpeg, and no HTTP
or TLS client crate. `about.toml` accepts the same list.

## Release key

`scripts/sign_sums.py` signs `SHA256SUMS.txt` with the base64 Ed25519
seed in the `RELEASE_SIGNING_KEY` repository secret; a tag cannot be
released without it. The public half is `RELEASE_PUBLIC_KEY` in
`crates/pixtray-app/src/update.rs`. LasFar keeps an offline copy of the
seed. To rotate: ship a release (signed with the old key) whose
`update.rs` holds the new public key, then replace the secret.

## Code signing

Without a certificate the build is unsigned (SmartScreen may ask "Run
anyway") and the notes say so. To sign, add two repository secrets:
`WINDOWS_SIGN_PFX_BASE64` (the `.pfx`, base64) and
`WINDOWS_SIGN_PASSWORD`. `scripts/sign.ps1` then signs and verifies the
exe and the installer with a SHA-256 timestamp.

## MCP registry

After Publish, `docs/launch/server.json` goes to the registry: set the
version, the `.mcpb` URL and its `fileSha256` (from `SHA256SUMS.txt`),
then `mcp-publisher login github` and `mcp-publisher publish`. Check a
bundle locally with
`npx @anthropic-ai/mcpb validate manifest.json` (unzip it first).
