// Lo que sale mal: una descarga dañada, un servidor que no arranca y uno que se cae.
import { rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, apagar, crear, encender, state } from '../steps.mjs';
import { anchos } from '../review.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  writeFileSync(join(p.dir, 'rotos'), '');
  await p.click('Crear servidor');
  await p.text('Descarga de Minecraft');
  await p.type('css:#nombre', 'Se rompe');
  await p.click('css:.summary .btn-main');
  await p.wait(200);
  await p.shot('90-falta-aceptar');
  ok(await p.js(`document.activeElement.type`) === 'checkbox', 'lleva a la casilla que falta');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.until(`${state} === 'Sin instalar'`, 'sin instalar', 20000);
  await p.wait(200);
  await p.shot('91-sin-instalar');
  console.log('sin instalar:', await p.js(`document.querySelector('.notice').innerText`));
  rmSync(join(p.dir, 'rotos'));
  await p.wait(150);
  await p.click('Reintentar');
  await apagado(p, 'instalado al reintentar');
  await p.wait(550);

  const files = join(p.dir, 'bonfire', 'servidores', 'se-rompe', 'servidor');
  writeFileSync(join(files, 'falla.txt'), 'java.lang.UnsupportedClassVersionError: algo raro');
  await p.click('css:.camp-head .btn-main');
  await p.until(`${state} === 'Se cerró'`, 'se cerró', 20000);
  await p.wait(200);
  await p.shot('92-no-arranca');
  console.log('no arranca:', await p.js(`document.querySelector('.notice').innerText`));
  ok(await p.js(`document.querySelectorAll('.toast').length`) === 0, 'no lo cuenta dos veces');
  await p.click('Ver la consola');
  await p.wait(300);
  await p.shot('93-consola-con-errores');
  await p.click('Avisos y errores');
  await p.wait(200);
  ok(await p.js(`[...document.querySelectorAll('.log [data-level]')].every(e => ['warn', 'error'].includes(e.dataset.level))`), 'solo avisos y errores');
  rmSync(join(files, 'falla.txt'));
  await p.wait(550);
  await encender(p);

  await p.type('css:.console .order .input', 'crash');
  await p.key('Enter', 'Enter', 13);
  await p.until(`${state} !== 'Encendido, sin nadie jugando'`, 'caído');
  await p.until(`${state} === 'Encendido, sin nadie jugando'`, 'encendido de nuevo', 20000);
  await p.wait(550);

  // Las flechas traen lo ya escrito, y al bajar vuelve lo que estaba a medias.
  const order = `document.querySelector('.console .order .input').value`;
  const arrow = way => p.key('Arrow' + way, 'Arrow' + way, way === 'Up' ? 38 : 40);
  await p.type('css:.console .order .input', 'say ho');
  await arrow('Down');
  ok(await p.js(order) === 'say ho', 'bajar sin haber subido no borra nada');
  await arrow('Up');
  ok(await p.js(order) === 'crash', 'subir trae lo último');
  await arrow('Up');
  await arrow('Down');
  ok(await p.js(order) === 'say ho', 'y al bajar vuelve lo que se escribía: ' + await p.js(order));
  await apagar(p);

  // Un sitio que no contesta no se confunde con uno que no tiene nada.
  await crear(p, 'Sin respuesta', { kind: 'Fabric', version: '26.3' });
  const down = join(p.dir, 'caidos');
  const back = async () => { rmSync(down); await p.wait(120); };
  const fall = async () => { writeFileSync(down, ''); await p.wait(120); };
  await fall();
  await p.click('Mods');
  await p.text('Reintentar');
  await p.wait(200);
  await p.shot('94-buscar-sin-respuesta');
  await anchos(p, ok)('sin-respuesta', [320]);
  await back();
  await p.click('Reintentar');
  await p.until(`document.querySelectorAll('button.hit').length > 0`, 'resultados al reintentar');
  await fall();
  await p.click('css:button.hit');
  await p.text('No se pudieron consultar');
  await p.wait(350);
  await p.shot('95-ficha-sin-respuesta');
  await back();
  await p.click('css:.dialog .link');
  await p.until(`document.querySelector('#version-mod')?.value`, 'versiones al reintentar');
  await p.key('Escape', 'Escape', 27);
  await p.until(`!document.querySelector('.dialog')`, 'cerrado');
});
