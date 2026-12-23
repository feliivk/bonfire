// Damaged files, and an abrupt close with the server on.
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { out, run } from '../remote.mjs';
import { isOff, make, turnOn } from '../steps.mjs';

const dir = join(out, 'damaged');
rmSync(dir, { recursive: true, force: true });
for (const d of ['servidores/broken', 'perfiles']) mkdirSync(join(dir, 'bonfire', d), { recursive: true });
writeFileSync(join(dir, 'bonfire/servidores/broken/bonfire.json'), '{ "name": ');
writeFileSync(join(dir, 'bonfire/perfiles/terraria.toml'), 'id = 3');

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.text('Something went wrong');
  await p.shot('110-notices');
  console.log('notices:', await p.js(`document.querySelector('.notice').innerText`));
  // A second bonfire finds this window by its class.
  const find = `Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string t);'; [W.U]::FindWindowW('BonfireVentana', [NullString]::Value) -ne 0`;
  ok(execFileSync('powershell', ['-NoProfile', '-Command', find]).toString().trim() === 'True', 'the window has its class');
  await p.click('Got it');
  await p.gone('Something went wrong');
  await make(p, 'All at once', { flame: 'cereza' });
  await turnOn(p);
  p.app.kill();
  for (let i = 0; i < 100 && !p.ended(); i++) await p.wait(50);
  ok(p.ended(), 'closed all at once');
});

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('All at once');
  await p.text('It\'s still on from last time');
  await p.wait(300);
  await p.shot('111-orphan');
  await p.click('css:.camp-head .btn-main');
  await isOff(p);
  await p.wait(550);
  await turnOn(p);
  ok(true, 'it turns on again');
  // The window fails inside. The program has to end: if it stayed waiting for the server, another
  // could not be opened.
  p.js(`(e => { e.src = '/%FF'; })(new Image())`).catch(() => {});
  for (let i = 0; i < 200 && !p.ended(); i++) await p.wait(50);
  ok(p.ended() && p.log().includes('warning: Something failed in bonfire.'), 'tells about it and ends');
});

// A drawing that does not exist, like the one someone else's server may bring.
const saved = join(dir, 'bonfire/servidores/all-at-once/bonfire.json');
writeFileSync(saved, JSON.stringify({ ...JSON.parse(readFileSync(saved, 'utf8')), icon: { drawing: '../../%FF' } }));

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('All at once');
  await p.text('It\'s still on from last time');
  ok(await p.js(`document.querySelector('.camp-title img')?.getAttribute('src').includes('/fuego-')`), 'the fire goes in its place');
  await p.until(`document.querySelector('.camp-title img').naturalWidth > 0`, 'and it is seen');
  await p.click('css:.camp-head .btn-main');
  await isOff(p);
});
