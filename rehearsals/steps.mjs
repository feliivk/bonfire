// What several scripts repeat.
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import net from 'node:net';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';
import { say } from './remote.mjs';

export const state = `document.querySelector('.camp-name .status span')?.textContent`;

/** Waits until the open server is off and ready. */
export const isOff = (p, what = 'off') => p.until(`${state} === ${JSON.stringify(say('Off'))}`, what, 20000);

export async function make(p, name, { flame = 'brasa', land, kind = 'Paper', template, version } = {}) {
  await p.click('Create server');
  await p.text('Download of');
  await p.type('css:#name', name);
  await p.click(`css:.create [data-flame=${flame}] input`);
  if (land) await p.click(`css:.lands [data-land=${land}] input`);
  if (template) await p.click(template);
  await p.click(kind);
  await p.wait(150);
  if (version) await p.choose('#version', version);
  await p.text('Download of');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await isOff(p, 'installed');
}

// The big button takes half a second to respond again, so a double click does not turn on and off.
export async function turnOn(p) {
  await p.click('css:.camp-head .btn-main');
  await p.until(`document.querySelector('.camp').dataset.light === 'high'`, 'on', 20000);
  await p.wait(550);
}

export async function turnOff(p) {
  await p.click('Turn off');
  await isOff(p);
  await p.wait(550);
}

/** Joins like Minecraft: the first line is the name. With `from`, from where the tunnel leaves
 *  each friend: 127.77.0.1 is the first one invited. */
export function joinGame(address, name, from) {
  const [host, port] = address.split(':');
  return new Promise((r, j) => {
    const s = net.connect({ port: +port, host, localAddress: from }, () => s.write(name + '\n'));
    s.once('data', () => r(s));
    s.on('error', j);
  });
}

export const addressOf = p => p.js(`document.querySelector('.address').innerText`);

/** A command for the rehearsal window. It appears already written: half done it would be read
 *  empty. */
export function tell(p, file, what) {
  const path = join(p.dir, file);
  writeFileSync(path + '.part', what);
  renameSync(path + '.part', path);
}

/** What Windows does to the window: see `app/examples/rehearsal.rs`. */
export const windows = (p, what) => tell(p, 'window.txt', what);

/** The same, and waits for what the window answers. */
export async function answer(p, what) {
  const file = join(p.dir, 'window-said.txt'), said = () => existsSync(file) && readFileSync(file, 'utf8');
  rmSync(file, { force: true });
  windows(p, what);
  for (let i = 0; i < 80 && !said(); i++) await p.wait(50);
  return said();
}

/** What the browser "downloads" to the Downloads folder. */
export const arrive = (p, file) => tell(p, 'arrive.txt', file);

/** The last page that would have been opened in the browser. */
export const opened = p => { try { return readFileSync(join(p.dir, 'browser.txt'), 'utf8'); } catch { return ''; } };

/** What gets "chosen" the next time the Windows window opens. */
export const pick = (p, path) => tell(p, 'pick.txt', path);

const str = t => { const b = Buffer.from(t), n = Buffer.alloc(2); n.writeUInt16BE(b.length); return Buffer.concat([n, b]); };
const tag = (id, name, body) => Buffer.concat([Buffer.from([id]), str(name), body]);
const end = Buffer.from([0]);

/** A Minecraft world with the bare `level.dat`. */
export function makeWorld(saves, folder, { name, version, played }) {
  const long = Buffer.alloc(8);
  long.writeBigInt64BE(BigInt(played));
  const data = Buffer.concat([
    tag(8, 'LevelName', str(name)), tag(4, 'LastPlayed', long),
    tag(10, 'Version', Buffer.concat([tag(8, 'Name', str(version)), end])), end,
  ]);
  const dir = join(saves, folder);
  mkdirSync(join(dir, 'region'), { recursive: true });
  writeFileSync(join(dir, 'level.dat'), gzipSync(Buffer.concat([tag(10, '', Buffer.concat([tag(10, 'Data', data), end]))])));
  writeFileSync(join(dir, 'region', 'r.0.0.mca'), Buffer.alloc(50000, 1));
}
