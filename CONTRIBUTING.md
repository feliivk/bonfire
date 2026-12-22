# Contributing

Thank you for looking at the code. The window, the comments and the notes in `docs/` are
in Spanish. Issues, commits and pull requests are in English, but if English is hard for
you, write in Spanish.

## Reporting a problem

Say what you did, what you expected and what happened, with the version (click on the name
at the top left) and your system. Look through a server's console before pasting it: it
has player names and IP addresses.

If it is a security problem, do not open an issue. [SECURITY.md](SECURITY.md) says how to
report it in private.

## Building it

You need stable [Rust](https://rustup.rs) and, to run the rehearsals, Node 22 or newer.

**Windows:** the C++ tools of Visual Studio.

**Debian and Ubuntu:**

```bash
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev libssl-dev
```

**Arch:**

```bash
sudo pacman -S --needed base-devel webkit2gtk-4.1 xdotool libayatana-appindicator openssl
```

Then `cargo run -p bonfire` opens it. The first build takes a few minutes.

## Before a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
node ensayos/corre.mjs      # Windows only: drives the real window, off screen
```

- One thing per pull request. If it changes the window, add a screenshot.
- For something big, open an issue first, so that nobody works for nothing.
- Do not copy code from other projects, even if their license allows it.

## License of what you contribute

What you contribute is published under the license of the project, the
[AGPL-3.0](LICENSE). You keep your copyright.
