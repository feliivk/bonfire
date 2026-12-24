// The first tunel.exe, the one with no window, joins with a current code. It goes over the
// internet, so it only runs if asked. That program only speaks Spanish.
import { spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { out, root, run } from '../remote.mjs';
import { make, turnOn, joinGame } from '../steps.mjs';

const home = join(out, 'compatible-notebook');
rmSync(home, { recursive: true, force: true });
mkdirSync(home, { recursive: true });
copyFileSync(join(root, 'tunnel', 'dist', 'tunel.exe'), join(home, 'tunel.exe'));
let old, said = '';
await run({ env: { REHEARSAL_NETWORK: 'internet' } }, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'From the laptop', { flame: 'lavanda' });
  await turnOn(p);
  await p.type('css:#invite', 'notebook');
  await p.click('Invite');
  await p.text('juego-');
  const code = (await p.js(`document.querySelector('.code').innerText`)).trim();
  old = spawn(join(home, 'tunel.exe'), ['entrar', code], { cwd: home, env: { ...process.env, USERPROFILE: home } });
  for (const pipe of [old.stdout, old.stderr]) pipe.on('data', d => said += d);
  for (let i = 0; i < 300 && !/Conexión (directa|por)/.test(said); i++) await p.wait(100);
  const address = said.match(/127\.0\.0\.1:\d+/)?.[0];
  ok(!!address, 'the old program joins');
  if (!address) return;
  const friend = await joinGame(address, 'TheNotebook');
  await p.text('Playing as TheNotebook');
  ok(true, 'who plays is shown');
  friend.destroy();
});
old?.kill();
console.log('old program:', said.replace(/juego-[a-z2-7]+/g, 'juego-…').slice(0, 700));
