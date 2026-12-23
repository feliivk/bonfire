# Security

## Reporting a problem

Please do not open a public issue. [Report it in private][report]: only the maintainer can
read it. Say which version you use and how to reproduce it.

Only the latest version gets fixes.

## What is protected

- **The connection.** Traffic between two PCs is encrypted from end to end, also when it
  goes through a relay ([iroh](https://www.iroh.computer)). An invite works for one PC, and
  taking the access away cuts it at that moment.
- **The host's PC.** Servers listen on `127.0.0.1`. A friend only reaches the ports of the
  game, and only while the server is on.
- **The friend's PC.** Whoever invites cannot choose which ports are opened there, nor
  where downloads come from.
- **Files made by others.** Modpacks, maps and imported servers cannot write outside their
  folder. Downloads are checked against the hash their source publishes. Fabric publishes
  none for its server: there, bonfire only checks that what arrived is a program.
- **The world.** Whatever could damage it makes a backup first and swaps at the end.

## What is not

- **A server, a mod or a plugin is a program.** It can do whatever you can do on your PC.
  Only install what you trust.
- **The first download.** The signature below protects updates. The first time, you trust
  GitHub and this account, unless you check the file yourself.
- **Friends see your IP address** with a direct connection. Someone whose access you took
  away can still tell whether you are online.
- **Without account checks** (`online-mode=false`), anyone who has access can use any name.
- `amigos.json` (who can join your servers) and `conexiones.json` (the servers you join), in the
  data folder, hold private keys. Do not share them.

## How updates are signed

On Windows, bonfire replaces itself with a newer version when you press the button. A hash
next to the file would prove little: whoever got into the GitHub account could change both.
So the notice of each version (`novedades.json`) carries an Ed25519 signature over its
number, file, size, SHA-256 and list of changes. That list comes in Spanish and in English, each
with a signature of its own.

- The public key is inside the program (`KEYS`, in `engine/src/update.rs`).
- The private key only exists on the maintainer's PC and its backup, behind a passphrase that
  is asked for once the program is built. It has never been in this repository or in GitHub's
  secrets.
- That is why the Windows program is built on that PC. The workflow checks its signature,
  wraps it in the installer and builds the Linux packages from the tagged code.
- The `.msi` installs that same signed program, but the `.msi`, the `.deb` and the `.tar.gz`
  do not carry that signature: GitHub makes them from the tagged code, and says so in an
  attestation that anyone can check.
- Windows itself still warns about an unknown publisher: that needs a certificate this
  project does not have.

Whoever got into the account could still hide a new version, or offer an older signed one
that is newer than yours. They could not make you install one of their own.

`KEYS` can hold several, so that a version signed with the old key brings a new one. That
only works while the old one is at hand and nobody else has it. If it is lost or stolen, the
next version has to be installed by hand, and until then a PC keeps accepting what a thief
signs.

## Checking a download

Every release has a `SHA256SUMS` file. To check the signature as well, put
`novedades.json` and the `.exe` in a folder and, from a copy of this repository, run:

```bash
node tools/sign.mjs check path/to/folder
```

It compares with the key in that copy. Use one you already had, not one downloaded together
with the file.

For the `.msi`, the `.deb` and the `.tar.gz`, [GitHub's tool](https://cli.github.com) checks that
they were built here:

```bash
gh attestation verify path/to/file --repo feliivk/bonfire
```

[report]: https://github.com/feliivk/bonfire/security/advisories/new
