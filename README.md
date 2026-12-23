<div align="center">

<img src="docs/screenshots/logo.png" width="128" alt="">

# bonfire

**Game servers for you and your friends, without opening ports on the router.**

[![License: AGPL-3.0][license-badge]](LICENSE)
[![Made with Rust][rust-badge]](https://www.rust-lang.org)

[Installation](#installation) · [What's new](CHANGELOG.md) · [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md)

</div>

Set up a server, turn it on and send each friend a code. They paste it into their own
bonfire and join. Nobody touches the router, creates an account or needs to know about
networks. It runs Minecraft Java for now, with more games to come.

![The home page, with each server as a camp](docs/screenshots/home.png)

| | |
|---|---|
| **Host** | Vanilla, Paper, Fabric, NeoForge and Forge, each with the Java it needs. Start from a new world, one you already play, a downloaded map or a modpack. |
| **Play** | One button opens Minecraft. With Prism Launcher it joins by itself; with any other, the server shows up in Multiplayer. Voice chat and the live map come through the same connection. |
| **Look after it** | Automatic backups, schedules, restarts after a crash, and a hint about which mod is stopping the server from starting. |

![A server that is on, with friends around the fire](docs/screenshots/server.png)

- **Servers are instances.** Rename them, give them an icon, group, copy or export them,
  and create shortcuts that start them. Each one camps in its own landscape.
- **Bring what you have.** A server made by hand, an instance from Prism or another
  launcher, a modpack or a world. It always works on a copy.
- **Mods with their real name**, icon, version and source. Search Modrinth and Hangar from
  the window. CurseForge files come through your browser. Friends get the same mods in a
  file their launcher opens.
- **Change a modpack's version** without losing the world, and go back within 7 days.
- **Know who plays.** When they joined and for how long. Kick or ban with a click, or give
  someone back what they lost from a backup, without touching anyone else's things.
- **Settings in plain words**, plus an advanced page with the start command and
  `server.properties` as switches.

![The list of mods, with icon, version and where each one came from](docs/screenshots/mods.png)

<sub>The servers, players and mods in the screenshots are made up.</sub>

## Installation

Get the latest version from the [releases page][releases].

| System | File | How |
|---|---|---|
| Windows 10 and 11 | `bonfire-X.Y.Z.msi` | Double click. It installs without administrator rights and opens. |
| Windows 10 and 11 | `bonfire-X.Y.Z.exe` | Nothing to install: put it where you like and double click. |
| Ubuntu 22.04, Debian 12 or newer | `bonfire_X.Y.Z_amd64.deb` | `sudo apt install ./bonfire_X.Y.Z_amd64.deb` |
| Other Linux distributions | `bonfire-X.Y.Z-linux-x64.tar.gz` | Unpack it and run `bin/bonfire`. It needs WebKitGTK 4.1 (`webkit2gtk-4.1` on Arch). |

- Windows does not know the program yet and may warn you: **More info**, then **Run anyway**.
- On Windows, a button at the bottom left installs new versions from then on.
- Windows 10 should work the same, but nobody has tried it yet.
- **Linux is an early preview.** A real game has been played there, but nobody has joined from
  another PC yet. On some desktops, such as Hyprland, it does not keep the PC awake.

### Good to know

- It speaks English, Spanish (Latin America and Spain), Brazilian Portuguese, French, German
  and Italian. It starts in the language of your computer, and you can change it in the
  app's settings. No native speaker has read the last four yet: corrections are welcome.
- Your PC has to be on for the others to play. While a server runs, it is kept awake.
- With a direct connection your friends can see your IP address, as in any game between
  two PCs. When two networks refuse to connect directly, the traffic goes encrypted
  through a free relay, and it feels slower.

## Future features

- [ ] More games. Terraria and Icarus are the first candidates.
- [ ] Linux beyond a preview.

## Safety and security

- **One invite, one PC.** The first PC that uses a code keeps it, and you can take the
  access away at any moment.
- **Nothing is left open.** A server only listens on your own PC unless you ask otherwise.
- **Your world comes first.** Anything that could lose it makes a backup before starting.
- **On Windows, updates are signed** with a key that is not on GitHub, and bonfire takes no
  others.
- **No telemetry** and no accounts.

[SECURITY.md](SECURITY.md) explains what is protected, what is not, and how to report a
problem in private.

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains
how to build it, how the code is organized, how to translate it and what to check first.

```powershell
cargo run --release -p bonfire
```

## License

bonfire is free software under the [GNU Affero General Public License v3.0](LICENSE). You
can use, study, share and change it. If you share a changed version, or let others use one
over a network, its code has to be available under the same license.

The fonts, icons and libraries belong to their authors. Their licenses are in
[licenses.txt](app/assets/licenses.txt) and
[library-licenses.txt](app/assets/library-licenses.txt), and in the window when you
click on the name. This project has no relation to Mojang, Microsoft, CurseForge or
Modrinth.

[releases]: https://github.com/feliivk/bonfire/releases/latest
[license-badge]: https://img.shields.io/badge/license-AGPL--3.0-f2813a?style=flat-square
[rust-badge]: https://img.shields.io/badge/made_with-Rust-2b4f56?style=flat-square
