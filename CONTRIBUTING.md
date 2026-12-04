# Contributing to PixTray

Thanks for your interest. PixTray is early in development; before opening a
large pull request, please open an issue first so we can agree on the design.

## English only

Everything in this repository is written in English: issues, pull
requests, commit messages, code comments, documentation and every
Markdown file. Issues and pull requests in another language are closed
without review. (The app itself ships an English and a French interface;
the French strings live in the translation tables, and `README.fr.md` is
the one French document.)

## Reporting a bug

Use the bug report template. AI agents connected to PixTray can prepare
one with the `report_bug` MCP tool: the user approves it, secrets are
masked, and the agent files it with the user's own GitHub account.

## Ground rules

- `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo nextest run` must pass. CI enforces all three on Windows.
- No `unwrap()` / `expect()` outside tests.
- No new dependency with a copyleft license (GPL/AGPL/SSPL). `cargo deny check`
  enforces the allowlist in `deny.toml`.
- No telemetry. The only network call is the daily GitHub update check,
  which the user can turn off; any other network feature must be opt-in and
  off by default.
- The MCP server can *see* the screen and focus windows. It must never gain
  the ability to click, type, or inject input.

## Developer Certificate of Origin

By contributing, you certify the [DCO](https://developercertificate.org/):
sign off your commits with `git commit -s` (`Signed-off-by:` trailer).

## License

Unless you explicitly state otherwise, any contribution is licensed under the
project's GPL-3.0-or-later license.
