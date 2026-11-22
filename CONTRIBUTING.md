# Contributing to PixTray

Thanks for your interest. PixTray is early in development; before opening a
large pull request, please open an issue first so we can agree on the design.

## Ground rules

- `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo nextest run` must pass. CI enforces all three on Windows.
- No `unwrap()` / `expect()` outside tests.
- No new dependency with a copyleft license (GPL/AGPL/SSPL). `cargo deny check`
  enforces the allowlist in `deny.toml`.
- No telemetry, no network calls by default. Features that need the network
  are opt-in and off by default.
- The MCP server can *see* the screen and focus windows. It must never gain
  the ability to click, type, or inject input.

## Developer Certificate of Origin

By contributing, you certify the [DCO](https://developercertificate.org/):
sign off your commits with `git commit -s` (`Signed-off-by:` trailer).

## License

Unless you explicitly state otherwise, any contribution is licensed under the
project's dual MIT OR Apache-2.0 license.
