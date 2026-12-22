// Mods de varios sitios: buscar, leer la ficha, añadir, ordenar y quitar.
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../mando.mjs';
import { CLAVE, crear, elegir, encender } from '../pasos.mjs';

const rows = `[...document.querySelectorAll('.mods tbody tr')].map(r => r.querySelector('strong').innerText).join(', ')`;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Con mods', { flame: 'alma', kind: 'Fabric', version: '26.3' });
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'resultados');
  await p.wait(400);
  await p.shot('60-buscar-mods', { full: true });
  ok(await p.js(`document.querySelector('main').innerText.includes('pide una clave')`), 'sin clave avisa de que falta CurseForge');

  // La ficha: qué es, qué versión, y añadirlo.
  await p.click('css:.hit');
  await p.until(`document.querySelector('#version-mod')?.value`, 'versiones');
  await p.until(`!document.querySelector('.prose').innerText.includes('Leyendo')`, 'descripción');
  await p.wait(350);
  await p.shot('61-ficha');
  const first = await p.js(`document.querySelector('.dialog h2').innerText`);
  await p.click('css:.dialog .btn-main');
  await p.until(`!document.querySelector('.dialog') && document.querySelector('.hit').innerText.includes('Añadido')`, 'añadido');
  await p.wait(200);
  await p.shot('62-anadido');

  // Con la clave salen los de CurseForge.
  await p.click('Poner la mía');
  await p.type('css:#clave', CLAVE);
  await p.click('Guardar');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'mods de CurseForge');
  await p.click('Todos');
  await p.wait(700);
  await p.shot('63-todos-los-sitios', { full: true });
  ok(!(await p.js(`document.querySelector('main').innerText.includes('pide una clave')`)), 'con clave ya no avisa');
  await p.type('css:#buscar', 'zzzz');
  await p.text('Ninguno coincide con');
  await p.shot('64-sin-resultados');
  await p.type('css:#buscar', 'sodium');
  await p.until(`document.querySelectorAll('.hit').length === 1`, 'solo ese');
  await p.click('css:.hit');
  await p.until(`!document.querySelector('.dialog .btn-main').disabled`, 'se puede añadir');
  await p.click('css:.dialog .btn-main');
  await p.until(`!document.querySelector('.dialog')`, 'añadido');

  // La lista.
  await p.click('Instalados');
  await p.until(`document.querySelectorAll('.mods tbody tr').length >= 2`, 'la lista');
  await p.wait(300);
  await p.shot('65-instalados');
  const names = await p.js(rows);
  console.log('instalados:', names);
  ok(names === names.split(', ').sort((a, b) => a.localeCompare(b)).join(', '), 'van por nombre');
  await p.click('Última modificación');
  await p.wait(150);
  ok(await p.js(`document.querySelector('th.mod-date').getAttribute('aria-sort')`) === 'descending', 'se ordena por fecha');
  await p.type('css:#filtrar', 'sod');
  ok((await p.js(rows)).split(', ').length === 1, 'el filtro deja uno: ' + await p.js(rows));
  await p.type('css:#filtrar', '');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 2`, 'vuelven los dos');
  await p.click('css:.mods .switch');
  await p.until(`!!document.querySelector('.mods tr[data-off]')`, 'uno apagado');
  await p.shot('66-uno-apagado');
  await p.click('css:.mods tr[data-off] .switch');
  await p.until(`!document.querySelector('.mods tr[data-off]')`, 'encendido otra vez');

  // Cambiar de versión, y quitar.
  await p.click(first);
  await p.until(`document.querySelector('#version-mod')?.value`, 'versiones');
  await p.wait(350);
  await p.shot('67-ficha-del-instalado');
  const other = await p.js(`[...document.querySelectorAll('#version-mod option')].map(o => o.value).find(v => v !== document.querySelector('#version-mod').value) ?? ''`);
  if (other) {
    await p.choose('#version-mod', other);
    await p.click('Cambiar de versión');
    await p.until(`!document.querySelector('.dialog')`, 'cambiado');
    await p.click(first);
    await p.until(`document.querySelector('#version-mod')?.value === '${other}'`, 'queda la elegida');
  }
  console.log('otra versión:', other || 'no hay');
  const many = (await p.js(rows)).split(', ').length;
  await p.click('Quitar');
  await p.until(`!document.querySelector('.dialog') && document.querySelectorAll('.mods tbody tr').length === ${many - 1}`, 'quitado');

  // Encendido no se tocan.
  await encender(p);
  await p.text('Para cambiarlos, apaga antes el servidor.');
  ok(await p.js(`[...document.querySelectorAll('.mods .switch')].every(s => s.disabled)`), 'encendido no se tocan');
  await p.shot('68-encendido');
});
