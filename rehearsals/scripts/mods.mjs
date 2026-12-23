// Mods de varios sitios: buscar, leer la ficha, añadir, ordenar y quitar.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { anchos } from '../review.mjs';
import { apagar, bajar, crear, elegir, encender, navegador, state } from '../steps.mjs';

const rows = `[...document.querySelectorAll('.mods tbody tr')].map(r => r.querySelector('strong').innerText).join(', ')`;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Con mods', { flame: 'alma', kind: 'Fabric', version: '26.3' });
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'resultados');
  await p.wait(400);
  await p.shot('60-buscar-mods', { full: true });
  // El orden se le pide al sitio: el inventado da lo recién publicado al revés.
  const hits = `[...document.querySelectorAll('button.hit strong')].map(e => e.innerText).join()`;
  const usual = await p.js(hits);
  await p.choose('[aria-label=Ordenar]', 'publicados');
  await p.until(`${hits} === '${usual.split(',').reverse().join()}'`, 'lo nuevo primero');
  await p.choose('[aria-label=Ordenar]', 'relevancia');
  await p.until(`${hits} === '${usual}'`, 'como estaba');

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

  // Un mod no lo deja encender: se dice cuál, y enciende sin él.
  const failure = join(p.dir, 'bonfire', 'servidores', 'con-mods', 'servidor', 'falla.txt');
  const notice = `document.querySelector('.notice[data-bad]').innerText`;
  const broken = async (lines) => {
    writeFileSync(failure, lines.join('\n'));
    await p.wait(550);
    await p.click('css:.camp-head .btn-main');
    await p.until(`${state} === 'Se cerró'`, 'se cerró', 20000);
    await p.wait(200);
  };
  await broken([
    'con jei-2.0.jar',
    '[05:28:24] [main/ERROR] [minecraft/Main]: Failed to start the minecraft server',
    'net.minecraftforge.fml.LoadingFailedException: Loading errors encountered: [',
    '\tJust Enough Items (jei) has failed to load correctly',
    ']',
    '\tat net.minecraft.server.Main.main(Main.java:125)',
  ]);
  ok((await p.js(notice)).includes('Parece que es por Just Enough Items (JEI).'), 'dice cuál: ' + await p.js(notice));
  await p.shot('69-un-mod-falla');
  await anchos(p, ok)('un mod falla', [320, 414, 768]);
  await p.click('Encender sin él');
  await p.until(`${state} === 'Encendido, sin nadie jugando'`, 'encendido sin él', 20000);
  ok(await p.js(`document.querySelectorAll('.mods tr[data-off]').length`) === 1, 'queda apagado en la lista');
  await p.wait(550);
  await apagar(p);

  // Otro lo pide y está apagado: enciende con él.
  await broken(['sin jei-2.0.jar', "\tMod ID: 'jei', Requested by: 'lithium', Expected range: '[1,)', Actual version: '[MISSING]'"]);
  ok((await p.js(notice)).startsWith('Just Enough Items (JEI) está apagado'), 'dice que está apagado: ' + await p.js(notice));
  await p.shot('69b-un-mod-apagado');
  await p.click('Encender con él');
  await p.until(`${state} === 'Encendido, sin nadie jugando'`, 'encendido con él', 20000);
  await p.wait(550);
  await apagar(p);

  // Y si no está, lleva a buscarlo.
  await p.click('Copias');
  await broken(['sin nada.jar', "\t - Mod 'Lithium' (lithium) 1.0 requires any version of fabric-api, which is missing!"]);
  ok((await p.js(notice)).startsWith('Falta fabric-api'), 'dice cuál falta');
  await p.shot('69c-falta-un-mod');
  await p.click('Buscarlo');
  await p.until(`!!document.querySelector('.mods')`, 'en Mods');
  rmSync(failure);
  await p.wait(550);

  // Uno que se quita y vuelve no abre su hoja solo.
  const jei = 'Just Enough Items', total = await p.js(`document.querySelectorAll('.mods tbody tr').length`);
  await p.click(jei);
  await p.click('Quitar');
  await p.until(`!document.querySelector('.dialog') && document.querySelectorAll('.mods tbody tr').length === ${total - 1}`, 'quitado');
  elegir(p, join(p.dir, 'Descargas', 'jei-2.0.jar'));
  await p.click('Desde un archivo');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === ${total}`, 'puesto otra vez');
  await p.wait(300);
  ok(!await p.js(`!!document.querySelector('.dialog')`), 'su hoja sigue cerrada');

  // Encendido no se tocan.
  await encender(p);
  await p.text('Para cambiarlos, apaga antes el servidor.');
  ok(await p.js(`[...document.querySelectorAll('.mods .switch')].every(s => s.disabled)`), 'encendido no se tocan');
  await p.shot('68-encendido');
  await apagar(p);

  // Sin un mod que tenía, antes se guarda el mundo. Si no se puede, lo decide quien juega.
  const copies = join(p.dir, 'bonfire', 'copias', 'con-mods');
  rmSync(copies, { recursive: true, force: true });
  mkdirSync(join(copies, '..'), { recursive: true });
  writeFileSync(copies, 'aquí no cabe una carpeta');
  await p.click(jei);
  await p.click('Quitar');
  await p.until(`!document.querySelector('.dialog') && document.querySelectorAll('.mods tbody tr').length === ${total - 1}`, 'quitado');
  await p.click('css:.camp-head .btn-main');
  await p.until(`${state} === 'Se cerró'`, 'que no lo abra', 20000);
  await p.wait(200);
  ok((await p.js(notice)).startsWith('No se pudo guardar el mundo antes de abrirlo'), 'dice por qué: ' + await p.js(notice));
  ok(await p.js(`document.querySelectorAll('.toast').length`) === 0, 'y no lo cuenta dos veces');
  await p.shot('69d-sin-copia');
  await anchos(p, ok)('sin copia', [320, 768]);
  await p.click('Encender sin copia');
  await p.text('¿Encender sin copia?');
  await p.wait(350);
  await p.shot('69e-encender-sin-copia');
  await p.click('Cancelar');
  await p.gone('¿Encender sin copia?');
  ok(await p.js(state) === 'Se cerró', 'cancelar no lo abre');
  await p.click('Encender sin copia');
  await p.text('¿Encender sin copia?');
  await p.click('css:.dialog .btn-danger');
  await p.until(`${state} === 'Encendido, sin nadie jugando'`, 'encendido', 20000);
  await p.wait(550);
  await apagar(p);
});
