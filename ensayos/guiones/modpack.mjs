// Montar modpacks: los de Modrinth aquí mismo, y los de CurseForge con lo que
// baja el navegador o con la instancia de otro launcher.
import { run } from '../mando.mjs';
import { apagado, apagar, bajar, encender, navegador } from '../pasos.mjs';

const hits = `[...document.querySelectorAll('button.hit strong')].map(e => e.innerText).join()`;
const names = `[...document.querySelectorAll('.mods tbody tr')].map(r => r.querySelector('strong').innerText + (r.dataset.off === undefined ? '' : ' (no)')).join()`;

await run({ env: { ENSAYO_PC: '1' } }, async (p, ok) => {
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
  await p.text('Las versiones las elige su autor');
  await p.wait(300);
  await p.shot('54-ajustes-de-modpack');

  // En CurseForge se busca con el navegador.
  await p.click('Crear servidor');
  await p.click('Modpack');
  await p.text('Instancias de otros launchers');
  await p.text('Todavía no hay ninguno.');
  await p.wait(300);
  await p.shot('55-curseforge');
  await p.type('css:#buscar', 'cursed walking');
  await p.key('Enter', 'Enter', 13);
  await p.wait(200);
  ok(/^https:\/\/www\.curseforge\.com\/minecraft\/search\?.*search=cursed(%20|\+)walking/.test(navegador(p)), 'abre la búsqueda: ' + navegador(p));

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
  await p.click('css:.tab:nth-child(3)');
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
  await p.click('css:.tab:nth-child(3)');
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
});
