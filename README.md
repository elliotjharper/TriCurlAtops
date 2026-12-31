# TriCurlAtops

TriCurlAtops is a local-first desktop REST client for one person, in the same family as Insomnia and Yaak.
The name is a triceratops with cURL in the middle.

There is no account, no setup and no Save button.
All data stays on this computer, and credentials are stored as plain text.

It is a native Windows program written in Rust, with an [egui](https://github.com/emilk/egui) interface.

## Build it

You need stable Rust and the Visual Studio C++ build tools.
It was last built with Rust 1.101.

```bash
cargo build --release
```

This makes one file, `target/release/tricurlatops.exe`, which needs no installer.
Copy it anywhere and run it.
It is not signed, so Windows may ask you to confirm.

## Work on it

| Command | What it does |
|---|---|
| `cargo run` | Starts a debug build |
| `cargo test` | Runs every test |
| `cargo clippy --all-targets` | Checks for common mistakes |
| `cargo fmt` | Formats the code |

`cargo run` and the release build use the same data.
Set `TRICURLATOPS_DATA_DIR` to a folder to keep them apart.

To have the window tests save pictures of each screen in `target/tmp/shots`, set `TRICURLATOPS_SHOTS=1` and run
`cargo test --test window -- --test-threads=1`.

## Documentation

Start with the proposal.

| Document | Answers |
|---|---|
| [Proposal](docs/proposal.md) | What is it, what does it do, and what is left out? |
| [User flow](docs/user-flow.md) | What does a person do, screen by screen? |
| [Architecture](docs/architecture.md) | How do the parts fit together, and how is a request sent? |
| [File format](docs/file-format.md) | What is written to disk, and where? |
| [Security](docs/security.md) | What do we defend against, and how? |
| [Roadmap](docs/roadmap.md) | What is done, and what might come next? |
| [Decisions](docs/decisions.md) | What was chosen, and what was rejected? |

## Licence

TriCurlAtops is under the [MIT licence](LICENSE).
