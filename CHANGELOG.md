# Changelog

What changed in each version, newest first. The update window shows these lines as they are, except
in Spanish, which has [a list of its own](docs/changelog.es.md).

## 0.3.10 · 2026-12-24

If you play Minecraft 26.3 or newer, update: 0.3.9 cannot make a backup while the server is on.

### Added

- On Linux, Play opens the launchers you have installed, and the PC stays awake while a server is
  on. Some desktops, such as Hyprland, do not allow the second one yet.

### Changed

- The flame next to the name bonfire is gone: each server already has its own.
- In a wide window, the buttons of a server sit in the corner.

### Fixed

- Backups work again with the server on in Minecraft 26.3 and newer. None was being made, not even
  the automatic ones.
- Backups made from this version on remember the files they could not read, such as the database of
  a plugin, and going back to one no longer deletes them.
- Forge for older versions of Minecraft installs even if your Windows user name has an accent.
- A server with mods that never finishes turning off is closed also in Minecraft 26.3 and newer.
- A server can be turned on while another one downloads its Java, and right after turning off another
  one with voice chat.
- After a crash, the reason shown is from that time and not from an earlier one.
- If a friend's bonfire is on but you cannot join, it says why.
- The notices keep coming after changing the language.
- A friend you remove while their invite is being made no longer comes back to the list.
- A launcher installed while bonfire is open is found without opening bonfire again.
- Exporting a server with its world tells you when the file would go without it.
- Updating a mod whose file only changes its capitals no longer deletes it.
- On Linux, bonfire notices that a world is open before copying it, and what you copy reaches the
  other programs.

### Security

- A modpack from Modrinth can no longer bring its own operators, and the notice before installing it
  also counts the programs it carries in unusual folders.
- What a player writes in the game can no longer make bonfire throw a backup away.
- If two servers use the same port for their web map, your friends only see the one they were
  invited to.
- Opening a CurseForge modpack made by someone else is safer.

## 0.3.9 · 2026-12-23

### Added

- bonfire speaks seven languages: English, Spanish from Latin America and from Spain, Brazilian
  Portuguese, French, German and Italian. It starts in the one of your PC. If you already had
  bonfire, it stays in Spanish until you change it in the settings, at the top right.
- The source code is public. Click on the name at the top left to find the link.
- The update button works for everyone: until now, only a file placed next to the program could
  bring a new version.

### Fixed

- Leaving a friend's server and joining again right away keeps the same address.

### Security

- The installer and the Linux packages carry an attestation that says where they were built.
  SECURITY.md explains how to check it.
- The key that signs the updates is kept behind a passphrase.

## 0.3.8 · 2026-12-22

Everything here is about the Linux preview. On Windows nothing changes.

### Changed

- With a server on, closing the window minimizes it instead of hiding it next to the clock:
  some desktops never show that icon, and there was no way back.

### Fixed

- It opens on Arch and other distributions that carry newer libraries. All it needs is
  WebKitGTK 4.1.
- "Licenses" also lists the libraries that only the Linux build carries.

## 0.3.7 · 2026-12-22

### Added

- A Windows installer (`.msi`). It needs no administrator rights, adds bonfire to the Start
  menu and leaves your servers alone when you remove it.
- An early Linux preview, as a `.deb` package and as a plain `.tar.gz`.

### Changed

- A server that is shutting down shows its own fire burning out, so it no longer looks like
  the three dots next to it.
- bonfire is now free software, under the AGPL-3.0 license.

### Security

- Updates are signed, and only versions made with the maintainer's key are accepted. The
  key is not on GitHub.
- A file dropped next to the program, for example in Downloads, can no longer make it load
  someone else's code when it opens.
- The update window no longer shows any text that did not pass the signature check.

## 0.3.6 · 2026-12-22

### Changed

- Right-clicking an address, a code or a line of the console selects all of it, ready to
  copy.

### Fixed

- The right button no longer brings up a web page's menu, with "Reload" or "Print". It only
  offers copy and paste, and only where they are useful.
- Copying several lines of the console no longer leaves blank lines in between.

## 0.3.5 · 2026-12-22

### Added

- The PC no longer goes to sleep while a server is on. It can be turned off in the app's
  settings.
- A backup is made before opening the world without a mod it had, because what belongs to
  that mod would be lost. If there is no room for it, you decide.
- If the server program gets damaged, a button downloads it again.
- What could not be loaded can be retried, and errors say what happened in plain words.
- The licenses of the libraries can be read by clicking on the name.

### Changed

- Operator permission belongs to an account. If another one joins from the same PC, you are
  asked before it gets the permission.
- A large world has time to save completely when the server shuts down.
- Changing the Minecraft version asks first.
- Every dialog has a button to close it.

### Fixed

- Backups no longer fail because of a single unreadable file, and you can always go back to
  a good one even if the current world is damaged.
- Importing a server also brings its world when it was in another folder, and warns you if
  it is missing.
- The app no longer closes when you pick another version of a modpack and press "Cancel".
- A server's menu is no longer cut off at the bottom.
- Links always open in your browser, and only once even with a double click.

### Security

- More protection against codes, files and servers made with bad intentions.

## 0.3.4 · 2026-12-22

### Added

- Each server camps in its own landscape: forest, snow, desert, coast, cherry trees or cave.
- Friends see the same place as you.
- Snow falls in the snow, and petals among the cherry trees. They stop with the same switch
  as the fire.

### Fixed

- The home page no longer breaks when two people with the same name play at once.

## 0.3.3 · 2026-12-22

### Added

- A players page: who has joined, when, and how long they have played.
- Give someone back what they lost from a backup. Nothing happens to the world or to
  anyone else, and it can be undone.
- Kick or ban with a click, without typing commands.

## 0.3.2 · 2026-12-22

### Added

- The "Jugar" button opens Minecraft and, with Prism Launcher, joins the server directly.
- With any other launcher, servers that are on show up in Multiplayer by themselves. So do
  your friends' ones.
- The package with the server's mods opens directly in Prism Launcher or the Modrinth app.
- Minimizing the window can send it next to the clock.

### Changed

- The camp shrinks in Settings, Mods, Backups and Console, leaving more room for what you
  are looking at.

## 0.3.1 · 2026-12-22

### Added

- A gear at the top right with the app's settings: what closing it does, opening with the
  PC, the size of everything and how much disk it uses.
- Sort modpacks and mods by popularity, downloads or date.
- Start with a downloaded map or a world from another launcher, and keep its rules.
- Choose whether a new world has villages and structures, and how far it reaches.

### Changed

- Vanilla comes first in the list of server types, then Paper, Fabric, NeoForge and Forge.
- The welcome talks about playing with friends, not only about Minecraft.

### Fixed

- Pressing Alt no longer freezes the window.

## 0.3.0 · 2026-12-22

### Added

- CurseForge without a key: download the modpack with your browser, and it is recognized
  when it arrives.
- Create a server from an instance of Prism or another launcher, with its own mods.
- Change a modpack's version without losing the world, and go back within 7 days.
- When a mod stops the server from starting, the likely culprit is pointed out, and a click
  starts without it.
- When the allowlist keeps someone out, you are told and can let them in with a click.
- A button prepares the server's mods for your launcher, and for your friends' ones.
- Voice chat and the server's map reach your friends through the tunnel.
- The window can hide next to the clock while the server stays on. Turning off the PC saves
  the world first.

### Changed

- Automatic backups are made even if you only play a while each day.
- Servers with mods shut down in under half a minute.

### Fixed

- If the power goes out while restoring a backup or changing a modpack, it is finished or
  undone afterwards.

## 0.2.0 · 2026-12-22

### Added

- Servers are instances: give them a name, an icon and a group, copy them, export them and
  create shortcuts.
- Bring a server you already had and turn it on as it is.
- Install modpacks and mods from Modrinth, and plugins from Hangar.
- Each mod shows its icon, real name, version, date and where it came from.
- Change the start command and `server.properties` with switches.
- A button to update the program without installing it again.

### Changed

- It is called bonfire, with more even lettering across the window.

## 0.1.0 · 2026-12-21

### Added

- Create Minecraft servers and invite your friends with a code, without opening ports.
- Settings in plain words, templates, backups, a schedule and a console.
