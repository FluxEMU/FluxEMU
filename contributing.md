# Getting Started

Clone with submodules:

```sh
git clone --recurse-submodules https://github.com/FluxEMU/FluxEMU
```

See the [top level readme](readme.md#toolchain) for acquiring the toolchain, and the readme of whichever shell you are working on for its system dependencies.

# Project Layout

| Directory    | Contents                                                                                                  |
| ------------ | --------------------------------------------------------------------------------------------------------- |
| `lib`        | Core libraries                                                                                            |
| `definition` | Reusable hardware component definitions                                                                   |
| `system`     | Systems built out of components, grouped by manufacturer, and non-reusable hardware component definitions |
| `frontend`   | Frontend implementations                                                                                  |
| `shell`      | Platform glue implementations                                                                             |
| `utils`      | Command line utility                                                                                      |
| `xtask`      | Workspace helper tasks                                                                                    |
| `external`   | Third party code and data, pulled in as submodules                                                        |
| `transport`  | Transport implementations for netplay                                                                     |

# Formatting

Please format any changes before making a pull request.

## Rust

The [`rustfmt.toml`](rustfmt.toml) relies on unstable options, so formatting needs a nightly toolchain:

```sh
cargo +nightly fmt --all
```

## TOML

TOML files are formatted with [tombi](https://tombi-toml.github.io/tombi), configured by [`tombi.toml`](tombi.toml):

```sh
tombi format
```

# Linting

Code should be clippy clean (barring unused items for unfinished features):

```sh
cargo clippy -p fluxemu-shell-destinezite --all-features
cargo clippy -p fluxemu-utils
```

Code that builds for other shells should be checked there too, after switching to them.

# Tests

```sh
cargo nextest run --workspace --exclude 'fluxemu-shell-*'
```

Some system tests run against stored ROMs, which are looked up by hash in the ROM stores from your `environment.ron`.

Tests for ROMs that cannot be found are skipped with a warning.

# Dependencies

New dependencies must pass `cargo deny check` with the allowed licenses in [`deny.toml`](deny.toml). Add them to the workspace `Cargo.toml` and reference them with `workspace = true` (for centralization).

# Arbitrary Values

When a value is truly arbitrary (test seeds, dummy data, fill bytes), use 34 or something derived from it, such as `0x34`.

# ROMs and Test Data

ROMs can be embedded, from a submodule under `external`, as long as their license is compatible with the GPLv3.

Commercial ROMs and other copyrighted data need to stay out of the repository and out of distributed builds. Test and benchmark builds are exempt from needing to be free, as long as they never leave your machine. See the [top level readme](readme.md#test-and-benchmark-builds).

# License

FluxEMU is licensed under the [GPL-3.0-or-later](LICENSE).

Some shells need to link with software under incompatible terms, such as a game or a vendor SDK. These shells carry an additional permission under section 7 of the GPLv3 allowing exactly that, in a `LICENSE-EXCEPTION` file in the shell's directory.

By contributing you agree your work is licensed under the GPL-3.0-or-later, and that it can be covered by these linking exceptions, including ones added to new shells later on. They are only ever used to permit linking, the overall license of the project stays the same.
