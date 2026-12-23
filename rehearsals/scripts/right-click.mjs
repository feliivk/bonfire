// El botón derecho: copiar y pegar donde sirve, y nunca el menú de una página web.
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { crear, encender } from '../steps.mjs';

const EDITS = 'undo redo - cut copy paste selectAll';

await run({}, async (p, ok) => {
  const told = join(p.dir, 'menu.txt');
  const offered = async doing => {
    rmSync(told, { force: true });
    await doing();
    await p.wait(200);
    return existsSync(told) ? readFileSync(told, 'utf8') : '';
  };
  const over = q => offered(() => p.right(q));
  const chosen = () => p.js('String(getSelection()).trim()');
  const says = async (q, menu, what) => { const m = await over(q); ok(m === menu, `${what}: «${m}»`); };

  await p.resize(1180, 740);
  await p.click('Crear servidor');
  await p.text('Descarga de');
  await says('css:#nombre', EDITS, 'donde se escribe, cortar y pegar');
  await says('css:a.link', '', 'sobre un enlace, nada');
  await says('css:h1', '', 'sobre un título, nada');
  await p.click('css:.brand');
  await p.key('Escape', 'Escape', 27);

  await crear(p, 'Mundo de los viernes');
  await says('css:.address', 'copy', 'sobre la dirección, copiar');
  ok(await chosen() === await p.js(`document.querySelector('.address').innerText`), 'y queda elegida entera: ' + await chosen());
  await p.click('Consola');
  await p.text('Aquí verás lo que dice el servidor');
  await says('css:.order input', '', 'con las órdenes apagadas, nada');
  await says('css:.log', '', 'con la consola vacía, nada');

  await encender(p);
  await p.click('Consola');
  await p.text('For help, type');
  const line = n => `.log [data-level]:nth-child(${n})`;
  await says(`css:${line(2)} span`, 'copy', 'sobre un renglón de la consola, copiar');
  ok(await chosen() === await p.js(`document.querySelector('${line(2)} span').innerText`), 'el renglón sin la hora: ' + await chosen());
  // La hora la pinta el estilo: no se puede apuntar a ella por su nombre.
  const left = await p.js(`(r => ({ x: r.x + 12, y: r.y + r.height / 2 }))(document.querySelector('${line(3)}').getBoundingClientRect())`);
  const time = await offered(async () => {
    for (const type of ['mousePressed', 'mouseReleased']) await p.send('Input.dispatchMouseEvent', { type, ...left, button: 'right', clickCount: 1 });
  });
  ok(time === 'copy' && await chosen() === await p.js(`document.querySelector('${line(3)} span').innerText`), `y sobre su hora también: «${time}»`);
  // Lo que ya estaba elegido debajo no se toca.
  await p.js(`(e => getSelection().setBaseAndExtent(document.querySelector('${line(1)} span'), 0, e, e.childNodes.length))(document.querySelector('${line(3)} span'))`);
  await says(`css:${line(2)} span`, 'copy', 'con varios renglones elegidos, copiar');
  ok((await chosen()).split('\n').length === 3, 'los tres siguen elegidos, sin líneas en blanco en medio');
  await p.shot('230-consola-elegida');
  await says('css:.order input', EDITS, 'encendido, en las órdenes se pega');
  await says('css:.order button', '', 'sobre un botón, nada');

  // En la portada sale el menú de bonfire, y solo ese.
  await p.click('Servidores');
  await says('css:.tile', '', 'sobre un servidor, nada del navegador');
  ok(await p.js(`document.querySelectorAll('.menu [role=menuitem]').length`) > 3, 'y sí el menú de bonfire');
});
