// Los servidores como instancias: icono, grupo, copia, exportar y borrar.
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, crear, elegir, encender } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  const root = join(p.dir, 'bonfire', 'servidores');
  const record = id => JSON.parse(readFileSync(join(root, id, 'bonfire.json'), 'utf8'));
  const tiles = () => p.js(`[...document.querySelectorAll('.tile strong')].map(e => e.innerText).join(', ')`);
  await crear(p, 'Los viernes');
  await crear(p, 'Pruebas de Nico', { flame: 'alma', kind: 'Fabric', version: '26.3' });
  await p.click('Servidores');
  await p.wait(300);
  ok(await tiles() === 'Los viernes, Pruebas de Nico', 'los dos están en la portada: ' + await tiles());
  await p.shot('30-inicio');

  // El menú: con el botón derecho, y con el teclado.
  await p.right('css:.tile-open');
  await p.until(`!!document.querySelector('.menu')`, 'menú');
  await p.wait(100);
  await p.shot('31-menu');
  await p.key('ArrowDown', 'ArrowDown', 40);
  ok(await p.js(`document.activeElement.innerText.includes('Nombre, aspecto y grupo')`), 'las flechas recorren el menú: ' + await p.js('document.activeElement.innerText'));
  await p.key('Escape', 'Escape', 27);
  await p.gone('Crear atajo');

  // Nombre, aspecto y grupo.
  await p.right('css:.tile-open');
  await p.click('Nombre, aspecto y grupo');
  await p.until(`!!document.querySelector('.looks')`);
  await p.wait(350);
  await p.shot('32-estilo');
  await p.type('css:#nombre-nuevo', 'Noche de zombis');
  await p.click('css:.looks label:nth-child(4)');
  await p.type('css:#grupo', 'Con los del cole');
  await p.click('Guardar');
  await p.text('Con los del cole');
  await p.wait(300);
  await p.shot('33-con-grupo');
  ok(record('los-viernes').name === 'Noche de zombis' && record('los-viernes').group === 'Con los del cole', 'queda guardado');
  ok(await p.js(`!!document.querySelector('.den-icon')`), 'el icono nuevo está en su fogata');

  // Una imagen propia.
  writeFileSync(join(p.dir, 'mia.png'), Buffer.from(await p.js(`(() => { const c = document.createElement('canvas'); c.width = 200; c.height = 120; const x = c.getContext('2d'); x.fillStyle = 'teal'; x.fillRect(0, 0, 200, 120); x.fillStyle = 'gold'; x.fillRect(70, 30, 60, 60); return c.toDataURL('image/png').split(',')[1]; })()`), 'base64'));
  await p.click('css:.tile:nth-child(1) .tile-foot .btn-quiet');
  await p.click('Nombre, aspecto y grupo');
  elegir(p, join(p.dir, 'mia.png'));
  await p.click('css:.looks + .row .btn');
  await p.until(`!!document.querySelector('.looks img.smooth')`, 'mi imagen');
  await p.wait(200);
  await p.shot('34-mi-imagen');
  await p.click('Guardar');
  await p.wait(400);
  ok(existsSync(join(root, 'los-viernes', 'icono.png')) || JSON.stringify(record('los-viernes').icon).includes('picture') || typeof record('los-viernes').icon === 'object', 'la imagen queda guardada: ' + JSON.stringify(record('los-viernes').icon));

  // Plegar el grupo y cambiarle el nombre.
  await p.click('css:.group-name');
  await p.wait(250);
  ok(await p.js(`document.querySelectorAll('.tile').length`) === 1, 'plegado no se ven los suyos');
  await p.click('css:.group-name');
  await p.click('css:.group-head .btn-icon');
  await p.type('css:#nombre-grupo', 'Los viernes');
  await p.click('Guardar');
  await p.until(`document.querySelector('.group-name').innerText.includes('Los viernes')`, 'grupo con otro nombre');

  // Copia.
  await p.right('css:.tile-open');
  await p.click('Hacer una copia');
  await p.wait(350);
  await p.shot('35-copiar');
  await p.type('css:#nombre-copia', 'Zombis de prueba');
  await p.click('css:.dialog .btn-main');
  await apagado(p, 'copiado');
  await p.text('Copiado de');
  await p.shot('36-copiado');
  ok(record('zombis-de-prueba').group === 'Los viernes', 'la copia sigue en su grupo');

  // Exportar, y volver a traerlo.
  const zip = join(p.dir, 'zombis.zip');
  await p.click('Servidores');
  await p.right('css:.tile-open');
  await p.click('Exportar');
  await p.wait(350);
  await p.shot('37-exportar');
  elegir(p, zip);
  await p.click('css:.dialog .btn-main');
  await p.text('Todo quedó en «zombis.zip»', 20000);
  await p.shot('38-exportado');
  ok(existsSync(zip), 'el archivo existe');
  await p.click('Cerrar');
  await p.click('Crear servidor');
  await p.click('Importar');
  elegir(p, zip);
  await p.click('Elegir un archivo');
  await p.text('Se hace una copia');
  await p.shot('39-traer-exportado', { full: true });
  await p.type('css:#nombre', 'De vuelta');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await apagado(p, 'importado');

  // Encender desde la portada y borrar.
  await p.click('Servidores');
  await p.click('Encender De vuelta');
  await p.until(`!!document.querySelector('.tile .fire') || !!document.querySelector('.tile .spark')`, 'su fuego');
  await p.until(`[...document.querySelectorAll('.tile')].find(t => t.innerText.includes('De vuelta')).querySelector('.status').dataset.tone === 'on'`, 'encendido', 20000);
  await p.wait(900);
  await p.shot('40-inicio-encendido');
  await p.wait(300);
  await p.click('Apagar De vuelta');
  await p.until(`[...document.querySelectorAll('.tile')].find(t => t.innerText.includes('De vuelta')).querySelector('.status').innerText === 'Apagado'`, 'apagado', 20000);
  await p.click('Opciones de De vuelta');
  ok(await p.js(`[...document.querySelectorAll('.menu button')].map(b => b.innerText).join(', ')`), 'menú con el botón');
  await p.key('Escape', 'Escape', 27);
  await p.shot('41-inicio-final', { full: true });
});
