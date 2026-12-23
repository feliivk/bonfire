// La lista blanca: quien se queda fuera entra con un clic, y se cambia en Ajustes.
import net from 'node:net';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagar, crear, encender, jugar, puerto } from '../steps.mjs';
import { anchos } from '../review.mjs';

/** Llega a la puerta y se queda fuera. */
const tocar = (address, name) => new Promise((r, j) => {
  const [host, port] = address.split(':');
  const s = net.connect(+port, host, () => s.write(name + '\n'));
  s.resume();
  s.on('error', j);
  s.on('close', r);
});

await run({}, async (p, ok) => {
  const look = anchos(p, ok);
  await p.resize(1180, 740);
  await crear(p, 'Mundo de los viernes');
  const group = name => p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`);
  const inside = () => p.js(`[...document.querySelectorAll('.names li > span')].map(e => e.innerText).join()`);
  await p.click('Ajustes');
  await group('Servidor');
  await p.click('Lista blanca');
  await p.text('Quién está en la lista');
  ok(await p.js(`document.querySelector('#lista').disabled`), 'apagado no se puede cambiar');
  await encender(p);
  await p.until(`!document.querySelector('#lista').disabled`, 'que se pueda cambiar');

  await p.click('Amigos');
  const address = await puerto(p);
  await tocar(address, 'Steve_1');
  await p.text('No pudiste entrar');
  await p.wait(200);
  await p.shot('130-fuera-de-la-lista');
  await look('fuera-de-la-lista', [320]);
  await p.click('Dejar entrar');
  await p.gone('No pudiste entrar');
  const steve = await jugar(address, 'Steve_1');
  await p.text('Entró Steve_1');
  await tocar(address, 'Desconocido');
  await p.text('No pudiste entrar');
  await p.click('Ahora no');
  await p.gone('No pudiste entrar');

  await p.click('Ajustes');
  await group('Servidor');
  await p.until(`document.querySelectorAll('.names li').length === 1`, 'quién está');
  await p.type('css:#lista', 'Marta');
  await p.key('Enter', 'Enter', 13);
  await p.until(`document.querySelectorAll('.names li').length === 2`, 'dos en la lista');
  ok(await inside() === 'Marta,Steve_1', 'por orden: ' + await inside());
  ok(await p.js(`document.querySelector('#lista').value`) === '', 'el campo queda vacío');
  await p.type('css:#lista', 'Nadie');
  await p.click('Añadir');
  await p.text('no encontró a «Nadie»');
  await p.js(`document.querySelector('.names').scrollIntoView({ block: 'center' })`);
  await p.wait(100);
  await p.shot('131-lista-blanca');
  await look('lista-blanca', [320]);
  await p.click('Quitar a Marta de la lista');
  await p.until(`document.querySelectorAll('.names li').length === 1`, 'una menos');
  ok(!readFileSync(join(p.dir, 'bonfire', 'servidores', 'mundo-de-los-viernes', 'servidor', 'whitelist.json'), 'utf8').includes('Marta'), 'Minecraft la quitó de su archivo');
  // Quien cambió de cuenta sale dos veces en el archivo, y en la ventana una. La que
  // lleva un 3 es de cuando no se comprobaban: no le sirve a nadie, y no se cuenta.
  const folder = join(p.dir, 'bonfire', 'servidores', 'mundo-de-los-viernes', 'servidor');
  const file = join(folder, 'whitelist.json');
  const [old, zoe, other] = ['3000', '4000', '4001'].map((kind, i) => `0000000${i}-0000-${kind}-8000-000000000000`);
  const all = [...JSON.parse(readFileSync(file, 'utf8')), { uuid: other, name: 'steve_1' }, { uuid: old, name: 'Zoe' }, { uuid: zoe, name: 'Zoe' }];
  writeFileSync(join(folder, 'usercache.json'), JSON.stringify([{ uuid: zoe, name: 'Zoe' }]));
  writeFileSync(file, JSON.stringify(all));
  await p.until(`document.querySelectorAll('.names li').length === 2`, 'dos y no cuatro');
  await p.type('css:#lista', 'Marta');
  await p.key('Enter', 'Enter', 13);
  await p.until(`document.querySelectorAll('.names li').length === 3`, 'una más');
  ok(await inside() === 'Marta,Steve_1,Zoe', 'cada cual una vez: ' + await inside());
  await p.click('css:.toast button');
  await p.until(`!document.querySelector('.toast')`, 'sin el aviso de antes');
  await p.click('Quitar a Zoe de la lista');
  await p.until(`document.querySelectorAll('.names li').length === 2`, 'y se quita');
  ok(readFileSync(file, 'utf8').includes(old), 'la que no vale sigue en el archivo, sin estorbar');
  steve.destroy();
  await p.text('sin nadie jugando');
  await apagar(p);
});
