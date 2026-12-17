# opencode-worktrees

[![Release](https://github.com/Diegiwg/opencode-worktrees/actions/workflows/release.yml/badge.svg)](https://github.com/Diegiwg/opencode-worktrees/actions/workflows/release.yml)

A small Rune desktop app for viewing OpenCode sessions and removing worktrees.
It is deliberately simple: no server, no config file, no hidden state.

## What it does

- Loads sessions and worktrees **in parallel** on separate threads.
- Shows session titles and directories on the left.
- Shows worktree directories on the right, grouped by the project that owns them.
- Select a worktree, press **Remove**, then **Confirm** to delete it.

All data comes from the `opencode api` CLI. The app never reads tokens or connects
to a port directly, so it works with whatever server your CLI is using.

## Safety

Removal always uses `force: false`. Worktrees with uncommitted changes are not
deleted; the app reports the failure in the status area instead. Checkout
directories listed as projects themselves are never removed by this app.

## Requirements

- Rust (stable), via [rustup](https://rustup.rs)
- `opencode` on `PATH`, already signed in
- On Linux, `libxkbcommon.so.0` and `libwayland-client.so.0` for a visible window

## Run

```sh
cargo run
```

Headless render, useful for a quick check without a display:

```sh
cargo run -- --snap target/app.png
```

Print the element tree instead of opening a window:

```sh
cargo run -- --tree
```

Tests:

```sh
cargo test
```

## How it is built

- Rust 2024, Rune UI (pinned to a `dev` revision of `anomalyco/rune`).
- `std::thread` for parallel loading; a shared `Arc<Mutex<Shared>>` holds results.
- Rune's `setup` hook receives a `Waker`, and `poll` commits results into the view state.
- `serde_json` parses the CLI output; no other runtime dependencies.

## Releases

Pushing a `v*` tag (for example `v0.1.0`) runs `.github/workflows/release.yml`.
It builds the binary on Ubuntu, packages it as a `.tar.gz`, and publishes a
GitHub release with generated notes. You can also start the workflow manually
from the Actions tab.

## License

MIT
