// Dónde acampa cada servidor: se propone uno sin usar, se elige y se cambia después.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { crear, encender } from '../steps.mjs';
import { anchos } from '../review.mjs';

const elegido = `document.querySelector('.lands input:checked').closest('label').dataset.land`;
const visto = `document.querySelector('.camp .camp-lit').style.backgroundImage.match(/paisaje\\/([a-z]+)\\/([a-z]+)/)?.slice(1).join(' ')`;
/** Las imágenes que se ven, de verdad y enteras. */
const rotas = `(async () => {
  const urls = [...document.querySelectorAll('.lands img')].map(i => i.src);
  for (const e of document.querySelectorAll('.camp-dark, .camp-lit, .camp-air')) urls.push(getComputedStyle(e).backgroundImage.slice(5, -2));
  const bad = [];
  for (const src of urls) { const i = new Image(); i.src = src; try { await i.decode(); } catch { bad.push(src); } }
  return { all: urls.length, bad };
})()`;

await run({}, async (p, ok) => {
  const look = anchos(p, ok);
  await p.resize(1180, 740);
  const record = id => JSON.parse(readFileSync(join(p.dir, 'bonfire', 'servidores', id, 'bonfire.json'), 'utf8'));
  await crear(p, 'El primero');
  ok(record('el-primero').land === 'bosque', 'el primero acampa en el bosque: ' + record('el-primero').land);

  await p.click('Crear servidor');
  await p.text('Descarga de');
  ok(await p.js(elegido) === 'nieve', 'al siguiente se le propone otro sitio: ' + await p.js(elegido));
  ok(await p.js(visto) === 'nieve sol', 'y arriba se ve cómo queda: ' + await p.js(visto));
  let seen = await p.js(rotas);
  ok(seen.all === 9 && !seen.bad.length, 'todas las imágenes cargan: ' + JSON.stringify(seen));
  await look('paisajes-crear', [320, 414, 768, 1180, 1680]);
  await p.resize(1180, 740);

  // Con el teclado se recorren como cualquier otra lista.
  await p.js(`document.querySelector('.lands input:checked').focus()`);
  await p.key('ArrowRight', 'ArrowRight', 39);
  await p.wait(150);
  ok(await p.js(elegido) === 'desierto' && await p.js(visto) === 'desierto sol', 'la flecha pasa al siguiente: ' + await p.js(visto));
  await p.shot('210-crear-teclado');
  await p.type('css:#nombre', 'Las dunas');
  await p.click('css:.create [data-flame=cereza] input');
  await p.wait(200);
  ok(await p.js(`document.querySelector('.lands img').src.includes('/bosque/cereza')`), 'las postales cambian de luz con el fuego');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.until(`document.querySelector('.camp-name .status span')?.textContent === 'Apagado'`, 'instalado', 20000);
  ok(record('las-dunas').land === 'desierto', 'queda guardado: ' + record('las-dunas').land);
  await encender(p);
  await p.wait(1000);
  await p.shot('211-desierto');

  // Se cambia después, y en la portada cada uno está en su sitio.
  await p.click('Servidores');
  await p.wait(200);
  await p.right('css:.tile-open');
  await p.click('Nombre, aspecto y grupo…');
  await p.until(`!!document.querySelector('.dialog .lands')`, 'el diálogo');
  await p.wait(400);
  await look('paisajes-estilo', [320, 414, 1180]);
  await p.resize(1180, 740);
  await p.click('css:.lands [data-land=cueva] input');
  await p.wait(150);
  await p.shot('212-estilo');
  await p.click('Guardar');
  await p.until(`!document.querySelector('.dialog')`, 'guardado');
  await p.wait(300);
  const dens = await p.js(`[...document.querySelectorAll('.den .camp-dark')].map(e => e.style.backgroundImage.match(/paisaje\\/([a-z]+)/)[1]).join(' ')`);
  ok(dens === 'cueva desierto', 'cada uno en su sitio: ' + dens);
  await p.shot('213-portada');

  // Al pasar de uno a otro no se ve un hueco: la imagen ya estaba.
  await p.click('css:.tile-open');
  await p.wait(400);
  const gap = await p.js(`(async () => {
    const start = performance.now();
    performance.clearResourceTimings();
    [...document.querySelectorAll('.place')].find(e => e.innerText.includes('Las dunas')).click();
    while (!${visto}?.startsWith('desierto')) await new Promise(requestAnimationFrame);
    await new Promise(r => setTimeout(r, 400));
    return performance.getEntriesByType('resource').filter(e => e.name.includes('/paisaje/')).map(e => Math.round(e.duration));
  })()`);
  console.log('lo que tardó en pedirse cada paisaje:', JSON.stringify(gap));
});
