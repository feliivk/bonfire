// Montar modpacks y pasarlos a otra versión: los de Modrinth aquí mismo, y los
// de CurseForge con lo que baja el navegador o con la instancia de otro launcher.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, apagar, bajar, encender, navegador } from '../steps.mjs';
import { anchos } from '../review.mjs';

const hits = `[...document.querySelectorAll('button.hit strong')].map(e => e.innerText).join()`;
const dialog = `document.querySelector('.dialog')?.innerText`;
const names = `[...document.querySelectorAll('.mods tbody tr')].map(r => r.querySelector('strong').innerText + (r.dataset.off === undefined ? '' : ' (no)')).join()`;

await run({ env: { ENSAYO_PC: '1' } }, async (p, ok) => {
  const look = anchos(p, ok);
  await p.resize(1180, 740);
  await p.click('Crear servidor');
  await p.click('Modpack');
  await p.click('Modrinth');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'modpacks');
  await p.wait(300);
  await p.shot('50-modpacks');
  await p.click('css:.hit');
  await p.text('Qué trae');
  await p.until(`document.querySelector('#version')?.value`, 'versiones');
  await p.wait(300);
  await p.shot('51-modpack', { full: true });
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await apagado(p, 'montado');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length > 0`, 'sus mods');
  await p.wait(300);
  await p.shot('52-mods-del-modpack');
  ok(!(await p.js(`document.body.innerText.includes('Buscar versiones nuevas')`)), 'las versiones las manda el modpack');
  await p.click('css:.mod-open');
  await p.wait(500);
  await p.shot('53-ficha-de-modpack');
  await p.click('Cerrar');
  await encender(p);
  await apagar(p);
  await p.click('Ajustes');
  await p.click('General');
  await p.text('Para pasar a otra versión');
  await p.wait(300);
  await p.shot('54-ajustes-de-modpack');

  // Cuando su autor saca otra versión, se pasa a ella y se puede volver.
  await p.click('Mods');
  await p.click('Cambiar de versión');
  await p.until(`document.querySelector('#version-modpack')?.value`, 'las publicadas');
  ok(await p.js(`document.querySelector('.dialog .btn-main').disabled`), 'la que ya tiene no se elige');
  await p.key('Escape', 'Escape', 27);
  writeFileSync(join(p.dir, 'bluemap'), '');
  await p.wait(200);
  await p.click('Cambiar de versión');
  await p.until(`document.querySelectorAll('#version-modpack option').length === 2`, 'dos versiones');
  await p.wait(300);
  await p.shot('52a-otra-version');
  await look('otra-version', [320]);
  // Se puede dejar para otro día, con el botón o con Escape, y abrirlo otra vez.
  for (const leave of [() => p.click('css:.dialog .row-end .btn-quiet'), () => p.key('Escape', 'Escape', 27)]) {
    await p.click('Elegir');
    await p.text('¿Pasar a la 3.2?');
    await leave();
    await p.until(`!document.querySelector('.dialog')`, 'cerrado');
    await p.click('Cambiar de versión');
    await p.until(`document.querySelectorAll('#version-modpack option').length === 2`, 'dos versiones');
  }
  await p.click('Elegir');
  await p.text('¿Pasar a la 3.2?');
  await p.wait(300);
  await p.shot('52b-pasar-a-otra');
  await p.click('css:.dialog .row-end .btn-main');
  await p.text('Ya tiene la 3.2');
  await p.js(`document.querySelectorAll('.dialog details').forEach(d => d.open = true)`);
  await p.wait(300);
  await p.shot('52c-que-cambio');
  ok((await p.js(dialog)).includes('1 actualizado, 1 nuevo y 1 menos'), 'cuenta qué cambió: ' + await p.js(dialog));
  await p.click('Entendido');
  await p.text('Antes tenía la 3.1');
  await p.wait(300);
  await p.shot('52d-se-puede-volver');
  ok(await p.js(names) === 'Just Enough Items (JEI),Lithium', 'los mods de la nueva: ' + await p.js(names));
  await encender(p);
  await apagar(p);
  // La copia de antes del cambio trae el mundo, pero no los mods de entonces.
  await p.click('Copias');
  ok(await p.js(`document.querySelectorAll('.list .item').length`) === 1, 'el mundo no se guarda dos veces');
  await p.click('Volver a esta');
  await p.text('cuando el modpack estaba en la 3.1');
  await p.text('usa «Volver» en Mods');
  await p.wait(300);
  await p.shot('52f-copia-de-otra-version');
  await look('copia-de-otra-version', [320]);
  await p.click('Cancelar');
  await p.click('Mods');
  await p.click('Volver');
  await p.text('¿Volver a la 3.1?');
  await p.wait(300);
  await p.shot('52e-volver');
  await p.click('css:.dialog .btn-main');
  await p.until(`${names} === 'Create,Lithium'`, 'los de antes');
  ok(!(await p.js(`document.body.innerText.includes('Antes tenía')`)), 'solo se vuelve una vez');

  // En CurseForge se busca con el navegador.
  await p.click('Crear servidor');
  await p.click('Modpack');
  await p.text('Instancias de otros launchers');
  await p.text('Todavía no hay ninguno.');
  await p.wait(300);
  await p.shot('55-curseforge');
  await p.type('css:#buscar', 'cursed walking');
  await p.choose('[aria-label=Ordenar]', 'descargas');
  await p.key('Enter', 'Enter', 13);
  await p.wait(200);
  ok(/^https:\/\/www\.curseforge\.com\/minecraft\/search\?.*sortBy=total\+downloads.*search=cursed(%20|\+)walking/.test(navegador(p)), 'abre la búsqueda: ' + navegador(p));

  // Lo que llega a Descargas aparece solo; el de jugar dice qué falta.
  bajar(p, 'modpack.zip');
  await p.text('Tu navegador está descargando algo');
  await p.text('Falta su «Server Pack»');
  bajar(p, 'server-pack.zip');
  await p.until(`${hits}.split(',').length === 2`, 'el paquete del servidor');
  await p.wait(300);
  await p.shot('56-en-descargas', { full: true });
  await p.click('css:button.hit');
  await p.text('Se hace una copia');
  await p.wait(300);
  await p.shot('57-paquete-oficial', { full: true });
  ok(await p.js(`document.querySelector('.summary h2').innerText`) === 'Forge 1.20.1', 'se sabe qué lleva');
  await p.type('css:#nombre', 'Con el paquete');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await apagado(p, 'montado con el paquete oficial');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 2`, 'sus dos mods');

  // Con la instancia con la que ya se juega, y uno de sus mundos.
  await p.click('Crear servidor');
  await p.click('Modpack');
  await p.text('Instancias de otros launchers');
  const own = `[...document.querySelectorAll('button.hit')].at(-1)`;
  await p.until(`${own}.innerText.includes('4 mods')`, 'la instancia');
  await p.js(`${own}.click()`);
  await p.text('llegan apagados');
  await p.click('Seguir «El refugio»');
  await p.wait(300);
  await p.shot('58-instancia', { full: true });
  ok((await p.js(`document.querySelector('.facts').innerText.replace(/\\s+/g, ' ')`)).includes('Mundo El refugio'), 'sigue su mundo');
  await p.type('css:#nombre', 'Con la instancia');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await apagado(p, 'montado con la instancia');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 5`, 'sus cinco mods');
  await p.wait(300);
  await p.shot('59-mods-de-la-instancia');
  ok(await p.js(names) === 'Create,Dynamic Lights (no),Just Enough Items (JEI),Lo apagó el usuario (no),Sodium (no)', 'apagados los de jugar: ' + await p.js(names));
  ok(await p.js(`document.querySelectorAll('.mods tbody tr')[1].innerText.includes('solo sirve para jugar')`), 'y dice por qué');
  await p.click('Just Enough Items (JEI)');
  await p.wait(400);
  await p.shot('59b-ficha-de-curseforge');
  ok((await p.js(`document.querySelector('.dialog .prose').innerText`)).startsWith('Enseña todas'), 'cuenta qué hace');
  ok(await p.js(`document.querySelector('.dialog a').href`) === 'https://www.curseforge.com/projects/101', 'lleva a su página');
  await p.click('Cerrar');
  await encender(p);
  await apagar(p);

  // Sale otra versión: se baja su paquete y el servidor pasa a ella. Entonces la
  // instancia con la que se juega se queda atrás, y se dice.
  await p.click('Cambiar de versión');
  await p.text('La de ahora');
  bajar(p, 'Cursed Walking v3.4 Server Pack.zip');
  await p.until(`[...document.querySelectorAll('.dialog .hit strong')].some(e => e.innerText === 'v3.4')`, 'la nueva');
  await p.wait(300);
  await p.shot('59c-de-descargas');
  await look('de-descargas', [320]);
  await p.click('v3.4');
  await p.text('¿Pasar a la v3.4?');
  await look('pasar-a-otra', [320]);
  await p.click('css:.dialog .row-end .btn-main');
  await p.text('Ya tiene la v3.4');
  await p.wait(300);
  await p.shot('59d-que-cambio');
  await p.click('Entendido');
  await p.text('Juegas con otra versión');
  await p.wait(300);
  await p.shot('59e-otra-version', { full: true });
  await look('con-modpack', [320, 768]);

  // Quien prefiera cuidar los mods uno a uno, deja el modpack.
  await p.click('Ajustes');
  await p.click('General');
  await p.click('Dejar de seguirlo');
  await p.text('¿Dejar de seguir el modpack?');
  await p.wait(300);
  await p.shot('59f-dejar-el-modpack');
  await p.click('css:.dialog .btn-main');
  await p.text('Usa Forge 1.20.1');
  await p.click('Mods');
  await p.text('Buscar versiones nuevas');
  ok(!(await p.js(`document.body.innerText.includes('Cambiar de versión')`)), 'ya no sigue a ninguno');
});
