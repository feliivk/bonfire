// Prepares a version for distribution: compiles the program, leaves it in `dist` with its number
// and writes next to it, signed, the notice the update button reads.
//
//     node tools/release.mjs
//
// The number comes from Cargo.toml. What is new, from CHANGELOG.md and, for those who read it in
// Spanish, from docs/changelog.es.md. To send it there is deliver.mjs.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { changes } from './changes.mjs';
import { mine, ready, seal } from './sign.mjs';

/** Where in the file a table of the program is: 2 is its resources and 10, how it is loaded. */
function table(exe, which) {
  const head = exe.readUInt32LE(0x3c), optional = head + 24, sections = optional + exe.readUInt16LE(head + 20);
  const rva = exe.readUInt32LE(optional + 112 + 8 * which);
  for (let at = sections; at < sections + 40 * exe.readUInt16LE(head + 6); at += 40) {
    const start = exe.readUInt32LE(at + 12), from = exe.readUInt32LE(at + 20);
    if (rva >= start && rva < start + exe.readUInt32LE(at + 16)) return rva - start + from;
  }
  throw new Error(`The program does not have the table ${which}.`);
}

/** Whether it looks for its libraries only in Windows, and carries the manifest that keeps another
 *  file from changing that. */
function trustsOnlyWindows(exe) {
  const load = table(exe, 10), resources = table(exe, 2);
  const kinds = exe.readUInt16LE(resources + 12) + exe.readUInt16LE(resources + 14);
  const manifest = Array.from({ length: kinds }, (_, i) => exe.readUInt32LE(resources + 16 + 8 * i)).includes(24);
  return exe.readUInt16LE(load + 0x4e) === 0x800 && manifest;
}

const root = resolve(import.meta.dirname, '..');
const read = file => readFileSync(join(root, file), 'utf8');
const version = read('Cargo.toml').match(/\[workspace\.package\]\s+version = "([^"]+)"/)[1];
const told = file => {
  const lines = changes(file).find(one => one.version === version)?.lines;
  if (lines?.length) return lines;
  console.error(`Nothing is told about ${version} in ${file}`);
  process.exit(1);
};
const notes = told('docs/changelog.es.md'), notes_en = told('CHANGELOG.md');
// Before compiling, in case it is missing.
ready();

execFileSync(process.execPath, [join(import.meta.dirname, 'licenses.mjs')], { stdio: 'inherit' });
// What is going to be compiled, as it would be in a commit. `deliver.mjs` checks later that the tag
// has exactly that.
const index = join(tmpdir(), `bonfire-${process.pid}.index`);
copyFileSync(join(root, '.git', 'index'), index);
const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8', env: { ...process.env, GIT_INDEX_FILE: index } }).trim();
git('add', '-A');
const tree = git('write-tree');
rmSync(index);
// The compiler notes in the program which file each error comes from, with its full path: it would
// carry the username of whoever built it.
const hide = `target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=${homedir()}=~']`;
execFileSync('cargo', ['build', '--release', '--locked', '-p', 'bonfire', '--config', hide], { cwd: root, stdio: 'inherit' });
const built = join(resolve(process.env.CARGO_TARGET_DIR ?? join(root, 'target')), 'release', 'bonfire.exe');
const dist = join(root, 'dist'), file = `bonfire-${version}.exe`, body = readFileSync(built);
// `app/build.rs` puts it there. If it stopped doing so, nothing would show it.
if (!trustsOnlyWindows(body)) {
  console.error('The program would load libraries from the folder it is in. Look at app/build.rs.');
  process.exit(1);
}
if ([homedir(), homedir().replaceAll('\\', '/')].some(path => body.includes(path) || body.includes(Buffer.from(path, 'utf16le')))) {
  console.error(`The program has inside the path ${homedir()}.`);
  process.exit(1);
}
mkdirSync(dist, { recursive: true });
copyFileSync(built, join(dist, file));
// The one that gets opened. If it is already there, it is not touched: it updates itself with its
// button.
if (!existsSync(join(dist, 'bonfire.exe'))) copyFileSync(built, join(dist, 'bonfire.exe'));
const sha256 = createHash('sha256').update(body).digest('hex');
// The passphrase is asked here and not before: compiling also runs the libraries' code.
const notice = seal({ version, notes, notes_en, file, size: body.length, sha256 }, await mine());
writeFileSync(join(dist, 'novedades.json'), JSON.stringify(notice, null, 2) + '\n');
writeFileSync(join(dist, 'delivery.json'), JSON.stringify({ version, tree }) + '\n');
console.log(`dist/${file} · ${(body.length / 1e6).toFixed(1)} MB · ${notes.length} news items · signed`);
