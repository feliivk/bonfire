// Copias del mundo: hacerlas jugando, volver a una, cada cuánto se hacen y qué
// pasa cuando no se puede.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagar, crear, encender } from '../steps.mjs';
import { anchos } from '../review.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Mundo de los viernes');
  await p.click('Copias');
  await p.text('Todavía no hay ninguna');
  await p.shot('75-copias-vacio');
  await encender(p);
  await p.click('Hacer una copia');
  await p.text('La hiciste tú');
  await p.wait(300);
  await p.shot('76-copias-encendido');
  ok(await p.js(`[...document.querySelectorAll('.item .btn')].find(b => b.innerText.includes('Volver')).disabled`), 'encendido no deja volver');
  await apagar(p);
  await p.click('Volver a esta');
  await p.text('¿Volver a esta copia?');
  await p.wait(350);
  await p.shot('77-volver');
  await p.click('css:.dialog .btn-main');
  await p.text('Antes de un cambio');
  // La copia de antes sale en la lista mientras todavía se está volviendo.
  await p.until(`!document.querySelector('dialog[open]')`, 'la pregunta se cierra al terminar');
  await p.wait(200);
  await p.shot('78-copias');
  await p.choose('#copias-horas', '24');
  ok(await p.js(`document.querySelector('#copias-horas').value`) === '24', 'se elige cada cuánto');
  const all = await p.js(`document.querySelectorAll('.list .item').length`);
  await p.click('css:.list .item .btn-icon');
  await p.wait(350);
  await p.click('css:.dialog .btn-danger');
  await p.until(`document.querySelectorAll('.list .item').length === ${all - 1}`, 'una menos');

  // Con un archivo del mundo que no se deja leer no hay copia: se dice por qué, y
  // aun así se puede volver a una buena.
  const home = join(p.dir, 'bonfire', 'servidores', 'mundo-de-los-viernes', 'servidor');
  const world = join(home, readdirSync(home).find(f => existsSync(join(home, f, 'level.dat'))));
  writeFileSync(join(world, 'level.dat'), 'otro mundo');
  const part = join(world, 'region', 'r.0.0.mca');
  execFileSync('icacls', [part, '/deny', '*S-1-1-0:(RD)'], { stdio: 'ignore' });
  await p.click('Hacer una copia');
  await p.until(`!!document.querySelector('.toast, .notice')`, 'dice por qué no se pudo', 20000);
  await p.wait(200);
  await p.shot('79-no-se-pudo-copiar');
  console.log('no se pudo copiar:', await p.js(`document.querySelector('.toast, .notice').innerText`));
  await p.js(`document.querySelectorAll('.toast .btn').forEach(b => b.click())`);
  await p.click('Volver a esta');
  await p.text('¿Volver a esta copia?');
  await p.click('css:.dialog .btn-main');
  await p.text('¿Volver igual?', 20000);
  await p.wait(300);
  await p.shot('79b-volver-igual');
  await anchos(p, ok)('volver-igual', [320]);
  await p.click('css:.dialog .btn-main');
  await p.gone('¿Volver igual?', 20000);
  await p.wait(400);
  await p.shot('79c-quedo-aparte');
  console.log('después:', await p.js(`document.querySelector('.dialog')?.innerText`));
  ok(readFileSync(join(world, 'level.dat'), 'utf8') !== 'otro mundo', 'vuelve el mundo de la copia');
});
