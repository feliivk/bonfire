// Entrar con el código de un amigo, de principio a fin y por internet.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';

await run({ env: { ENSAYO_RED: 'internet', ENSAYO_AMIGO: '27481' } }, async (p, ok) => {
  await p.resize(1180, 740);
  const file = join(p.dir, 'codigo.txt');
  for (let i = 0; i < 400 && !existsSync(file); i++) await p.wait(100);
  const code = readFileSync(file, 'utf8').trim();
  await p.click('Entrar con un código');
  await p.wait(200);
  await p.shot('145-entrar');
  // Como llega: dentro de un mensaje y con texto alrededor.
  await p.type('css:#codigo', `Entra a mi servidor: ${code}`);
  await p.key('Enter', 'Enter', 13);
  await p.text('El código ya quedó unido a este PC', 40000);
  await p.wait(500);
  await p.shot('146-dentro', { full: true });
  await p.click('Entendido');
  await p.gone('El código ya quedó unido a este PC');
  ok(await p.js(`document.querySelector('h1').innerText`) === 'La isla de Marta', 'es su servidor');
});
