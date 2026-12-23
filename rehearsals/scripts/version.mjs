// Pasar un servidor a otra versión, con sus plugins, sin perder nada.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, apagar, crear, encender } from '../steps.mjs';
import { anchos } from '../review.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Se actualiza', { flame: 'sol', version: '26.2.1' });
  await p.wait(550);
  await encender(p);
  await apagar(p);
  await p.click('Plugins');
  for (const [i, name] of ['Chunky', 'BlueMap'].entries()) {
    if (i) await p.click('Añadir');
    await p.type('css:#buscar', name);
    await p.until(`document.querySelectorAll('.hit').length === 1 && document.querySelector('.hit').innerText.includes('${name}')`, name);
    await p.click('css:.hit');
    await p.until(`!document.querySelector('.dialog .btn-main').disabled`, 'se puede añadir');
    await p.click('css:.dialog .btn-main');
    await p.until(`!document.querySelector('.dialog')`, name + ' añadido');
  }
  const version = `document.querySelector('.settings select[aria-label="Versión nueva"]')`;
  const go = async name => { await p.click('Ajustes'); await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`); await p.wait(150); };
  await go('General');
  await p.text('Hay otra más nueva.');
  ok(await p.js(version + '.value') === '26.3', 'propone la estable más nueva');
  await p.shot('100-actualizar', { full: true });
  await p.click('Actualizar');
  await p.text('¿Pasar a la 26.3?');
  await p.wait(300);
  await p.shot('100b-pasar-a-otra');
  await anchos(p, ok)('pasar-a-otra', [320]);
  await p.click('css:.dialog .btn-main');
  await p.text('Usa Paper 26.3');
  await apagado(p, 'actualizado');
  ok(await p.js(`document.querySelectorAll('.toast').length`) === 0, 'sin avisos si todo tiene versión');
  await p.wait(550);
  ok(await p.js(version + '.value') === '', 'las de prueba hay que elegirlas');
  await p.choose('.settings select[aria-label="Versión nueva"]', '26.4.1');
  await p.click('Actualizar');
  await p.text('Es de prueba y puede fallar.');
  await p.click('css:.dialog .btn-main');
  await p.text('BlueMap está apagado');
  await p.shot('101-sin-version');
  console.log('aviso:', await p.js(`document.querySelector('.toast').innerText`));
  await p.js(`document.querySelector('.toast .btn').click()`);

  await p.click('Plugins');
  const all = `[...document.querySelectorAll('.mods .switch')].map(s => s.getAttribute('aria-label') + ': ' + s.checked).sort().join(', ')`;
  const used = () => p.js(all);
  await p.text('Apagado: no se encontró para la 26.4.1');
  await p.wait(200);
  await p.shot('102-plugin-apagado');
  ok(await used() === 'Usar BlueMap: false, Usar Chunky: true', 'solo queda apagado el que no tiene versión: ' + await used());
  await p.click('Buscar versiones nuevas');
  await p.text('No hay nada nuevo por ahora.');
  writeFileSync(join(p.dir, 'bluemap'), '');
  await p.wait(550);
  await p.click('Buscar versiones nuevas');
  await p.text('Se actualizó BlueMap.');
  await p.until(`${all} === 'Usar BlueMap: true, Usar Chunky: true'`, 'vuelve encendido');
  await p.click('Copias');
  await p.wait(200);
  // Entre un cambio y otro nadie abrió el mundo: la primera copia ya lo tiene.
  const copies = await p.js(`document.querySelectorAll('.list > li').length`);
  ok(copies === 1, 'una copia del mundo antes de cambiar: ' + copies);
});
