// Copias del mundo: hacerlas jugando, volver a una y cada cuánto se hacen.
import { run } from '../mando.mjs';
import { apagar, crear, encender } from '../pasos.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Mundo de los viernes');
  await p.click('Copias');
  await p.text('Todavía no hay ninguna');
  await p.shot('75-copias-vacio');
  await encender(p);
  await p.click('Hacer una copia');
  await p.text('La hiciste tú');
  await p.wait(300);
  await p.shot('76-copias-encendido');
  ok(await p.js(`[...document.querySelectorAll('.item .btn')].find(b => b.innerText.includes('Volver')).disabled`), 'encendido no deja volver');
  await apagar(p);
  await p.click('Volver a esta');
  await p.text('¿Volver a esta copia?');
  await p.wait(350);
  await p.shot('77-volver');
  await p.click('css:.dialog .btn-main');
  await p.text('Antes de un cambio');
  // La copia de antes sale en la lista mientras todavía se está volviendo.
  await p.until(`!document.querySelector('dialog[open]')`, 'la pregunta se cierra al terminar');
  await p.wait(200);
  await p.shot('78-copias');
  await p.choose('#copias-horas', '24');
  ok(await p.js(`document.querySelector('#copias-horas').value`) === '24', 'se elige cada cuánto');
  const all = await p.js(`document.querySelectorAll('.list .item').length`);
  await p.click('css:.list .item .btn-icon');
  await p.wait(350);
  await p.click('css:.dialog .btn-danger');
  await p.until(`document.querySelectorAll('.list .item').length === ${all - 1}`, 'una menos');
});
