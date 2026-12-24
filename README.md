# Cloud The World

![Cloud The World screenshot](assets/screenshots/ctu.png)

A simulation game where you build AWS architectures as a city and watch load, cost and
bottlenecks play out. Work in progress.

The game UI and the design documents are in Japanese.

## Features

- Place and connect services such as EC2, Lambda, RDS, SQS and ALB on the board
- Tune the architecture while watching load, queue backlog, security groups and alarms
- Import a CloudFormation JSON template, lay it out on the board, and inspect or edit its properties
- Export the template again (export stops when it finds secrets or inconsistencies)
- Save and restore the sandbox

The game makes no network calls and never talks to a real AWS account. Import and export
work on local files only.

## Requirements

- Rust 1.97.1 or later
- macOS on Apple Silicon. This is the only platform the game has been built and tested on.
- Windows is the planned release platform, but the game has not been built or tested there yet.
- Linux has not been tested either. Bevy on Linux usually needs system packages such as `libasound2-dev` and `libudev-dev`.

## Run

```bash
cargo run -p game_app
```

The workspace has two binaries (`game_app` and `sprite_prep`), so plain `cargo run` does not
pick one. Always pass `-p game_app`.

## Development

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
bash tools/check.sh all   # format, tests, lint and ledger checks in one go
```

| Crate | Role |
|---|---|
| `crates/sim_core` | Simulation core in plain Rust (no Bevy) |
| `crates/iac_core` | CloudFormation and CDK model, import and export |
| `crates/game_app` | The Bevy game |
| `crates/sprite_prep` | Tool that prepares sprite images |

Design documents live in [docs/](docs/README.md) (Japanese).

## License

The source code, documents and sprites are released under the [MIT License](LICENSE).

The font in `assets/fonts/` (PixelMplus) is not covered by the MIT License. It is distributed
under the M+ FONT LICENSE; see `assets/fonts/LICENSE_M+FONTS_E.txt`.

The sprites in `assets/sprites/` were generated with AI image tools. Their origin is recorded
in `assets/sprites/README.md`. No official AWS icons are included.

## Trademarks

This is an unofficial fan-made project. It is not affiliated with, endorsed by, or sponsored
by Amazon Web Services. AWS and Amazon Web Services are trademarks of Amazon.com, Inc. or its
affiliates.
