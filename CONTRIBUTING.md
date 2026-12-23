# Contributing

Thank you for looking at the code. Everything in it is in English, and so are issues, commits
and pull requests. If English is hard for you, write in Spanish.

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
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libssl-dev
```

**Arch:**

```bash
sudo pacman -S --needed base-devel webkit2gtk-4.1 openssl
```

Then `cargo run -p bonfire` opens it. The first build takes a few minutes.

## How the code is organized

| Folder | What it is |
|---|---|
| `tunnel/` | The connection between two PCs: invite codes and shared ports. It knows nothing about games. |
| `engine/` | The engine: servers, mods, backups and friends. It knows nothing about windows. |
| `engine/profiles/` | One file per game, with what is specific to it. |
| `app/` | The window. It asks the engine and draws. |
| `i18n/` | The languages the window speaks. |
| `rehearsals/` | Scripts that drive the real window as a person would. |
| `installer/`, `tools/` | Installers and release tools. |

The first line of each module says what it is for.

## Ground rules

- **Never put a world at risk.** Whatever could damage it makes a backup first, prepares the
  new version aside and swaps it in at the end.
- **Tests stay inside the PC.** They listen on `127.0.0.1` only, use folders of their own and
  never touch real servers.
- **No keys or secrets in the code**, and no terms accepted on anyone's behalf.
- **Errors say what to do next**, in a full sentence. The window never assumes that anyone
  knows about servers.
- **Comments say why**, not what the line does.
- **Colors, sizes and fonts** come from `app/assets/tokens.css`.
- **Do not copy code from other projects**, even if their license allows it.

## Translations

Every text people read is written in English in the code, inside `t!`. The other languages are
in [`i18n/locales/`](i18n/locales), one `.po` file each, which [Poedit](https://poedit.net) and
any text editor can open. Correcting one of those files is enough to help, without touching the
code.

- What goes between `{}` stays the same, and bonfire is always written in lowercase.
- After changing a text in the code, `UPDATE=1 cargo test -p i18n` puts the files in order: what
  is new comes in with an empty translation, and what nobody uses any more goes away.
- `es-ES.po` only has what Spain says in its own way. The rest comes from `es-419.po`.
- German and French take more room than English. On Windows, this says whether something no longer
  fits: `REHEARSAL_LANGUAGE=de node rehearsals/run.mjs widths-create widths-server`.
- A new language needs its file and its place in [`Language`](i18n/src/lib.rs).

bonfire was first written in Spanish, and what it saves on each PC still has those names, such as
the folder `servidores` or the file `amigos.json`. They do not change, not even to translate them:
people have servers in there, and two PCs with different versions have to understand each other.

## Before a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
node rehearsals/run.mjs      # Windows only: drives the real window, off screen
```

- One thing per pull request. If it changes the window, add a screenshot.
- For something big, open an issue first, so that nobody works for nothing.

## Commits

One line in English, as in [Conventional Commits](https://www.conventionalcommits.org):

```
feat: add a players page with playtime, kick, ban and item recovery
fix: stop the Alt key from freezing the window
```

The types are `feat`, `fix`, `docs`, `test`, `refactor`, `style`, `build`, `ci` and `chore`.
Imperative, lowercase after the type, no full stop and under 80 characters. One thing per
commit, and each one builds and passes its tests.

## License of what you contribute

What you contribute is published under the license of the project, the
[AGPL-3.0](LICENSE). You keep your copyright.
