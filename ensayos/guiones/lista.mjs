// La lista blanca: quien se queda fuera entra con un clic, y se cambia en Ajustes.
import net from 'node:net';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../mando.mjs';
import { apagar, crear, encender, jugar, puerto } from '../pasos.mjs';
import { anchos } from '../revisa.mjs';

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
  steve.destroy();
  await p.text('sin nadie jugando');
  await apagar(p);
});
