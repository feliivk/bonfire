// Mods de varios sitios: buscar, leer la ficha, añadir, ordenar y quitar.
import { run } from '../mando.mjs';
import { bajar, crear, encender, navegador } from '../pasos.mjs';

const rows = `[...document.querySelectorAll('.mods tbody tr')].map(r => r.querySelector('strong').innerText).join(', ')`;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Con mods', { flame: 'alma', kind: 'Fabric', version: '26.3' });
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'resultados');
  await p.wait(400);
  await p.shot('60-buscar-mods', { full: true });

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

  // CurseForge se abre en el navegador, con lo escrito y el Minecraft puesto.
  await p.type('css:#buscar', 'just enough');
  await p.click('Buscar en CurseForge');
  await p.wait(200);
  ok(/version=26\.3&.*search=just(%20|\+)enough/.test(navegador(p)), 'abre la búsqueda: ' + navegador(p));
  // Lo que se descargue aparece para añadirlo.
  bajar(p, 'jei-1.0.jar');
  await p.text('Recién descargados');
  await p.wait(300);
  await p.shot('63-recien-descargado', { full: true });
  ok(await p.js(`document.querySelectorAll('main div.hit').length`) === 1, 'uno solo');
  await p.click('css:div.hit .btn');
  await p.gone('Recién descargados');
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
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 3`, 'la lista');
  await p.wait(300);
  await p.shot('65-instalados');
  // Quien lo tiene también juega.
  await p.click('Preparar para mi launcher');
  await p.text('Listo para tu launcher');
  await p.wait(350);
  await p.shot('65b-paquete');
  await p.key('Escape', 'Escape', 27);
  await p.gone('Listo para tu launcher');
  const names = await p.js(rows);
  console.log('instalados:', names);
  ok(names === names.split(', ').sort((a, b) => a.localeCompare(b)).join(', '), 'van por nombre');
  await p.click('Última modificación');
  await p.wait(150);
  ok(await p.js(`document.querySelector('th.mod-date').getAttribute('aria-sort')`) === 'descending', 'se ordena por fecha');
  await p.type('css:#filtrar', 'sod');
  ok((await p.js(rows)).split(', ').length === 1, 'el filtro deja uno: ' + await p.js(rows));
  await p.type('css:#filtrar', '');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 3`, 'vuelven los tres');
  await p.click('css:.mods .switch');
  await p.until(`!!document.querySelector('.mods tr[data-off]')`, 'uno apagado');
  await p.shot('66-uno-apagado');
  await p.click('css:.mods tr[data-off] .switch');
  await p.until(`!document.querySelector('.mods tr[data-off]')`, 'encendido otra vez');

  // Una versión nueva que se bajó a mano ocupa el lugar de la vieja.
  bajar(p, 'jei-2.0.jar');
  await p.text('Actualizar', 5000);
  await p.wait(300);
  await p.shot('66b-version-nueva-descargada');
  await p.click('Actualizar');
  await p.gone('Recién descargados');
  ok(await p.js(`[...document.querySelectorAll('.mods tbody tr')].find(r => r.innerText.includes('Just Enough')).querySelector('.mod-version').innerText`) === '2.0', 'queda la nueva');
  ok(await p.js(`document.querySelectorAll('.mods tbody tr').length`) === 3, 'y no las dos');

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
