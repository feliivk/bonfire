// El primer tunel.exe, el que no tenía ventana, entra con un código de
// ahora. Va por internet, así que solo se corre si se pide.
import { spawn } from 'node:child_process';
import { copyFileSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { out, root, run } from '../remote.mjs';
import { crear, encender, jugar } from '../steps.mjs';

const home = join(out, 'compatible-notebook');
rmSync(home, { recursive: true, force: true });
mkdirSync(home, { recursive: true });
copyFileSync(join(root, 'tunnel', 'dist', 'tunel.exe'), join(home, 'tunel.exe'));
let old, said = '';
await run({ env: { ENSAYO_RED: 'internet' } }, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Desde el notebook', { flame: 'lavanda' });
  await encender(p);
  await p.type('css:#invitar', 'notebook');
  await p.click('Invitar');
  await p.text('juego-');
  const code = (await p.js(`document.querySelector('.code').innerText`)).trim();
  old = spawn(join(home, 'tunel.exe'), ['entrar', code], { cwd: home, env: { ...process.env, USERPROFILE: home } });
  for (const pipe of [old.stdout, old.stderr]) pipe.on('data', d => said += d);
  for (let i = 0; i < 300 && !/Conexión (directa|por)/.test(said); i++) await p.wait(100);
  const address = said.match(/127\.0\.0\.1:\d+/)?.[0];
  ok(!!address, 'el programa viejo entra');
  if (!address) return;
  const friend = await jugar(address, 'ElNotebook');
  await p.text('Jugando como ElNotebook');
  ok(true, 'se ve quién juega');
  friend.destroy();
});
old?.kill();
console.log('programa viejo:', said.replace(/juego-[a-z2-7]+/g, 'juego-…').slice(0, 700));
