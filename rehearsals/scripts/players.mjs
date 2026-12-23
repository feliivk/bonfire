// Quién ha jugado: echar, vetar y devolverle a alguien lo que perdió.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagar, crear, encender, jugar, puerto } from '../steps.mjs';
import { anchos } from '../review.mjs';

await run({}, async (p, ok) => {
  const look = anchos(p, ok);
  const home = join(p.dir, 'bonfire', 'servidores', 'mundo-de-los-viernes', 'servidor');
  const orders = () => existsSync(join(home, 'ordenes.txt')) ? readFileSync(join(home, 'ordenes.txt'), 'utf8') : '';
  const row = name => `[...document.querySelectorAll('.person')].find(e => e.querySelector('strong').textContent.startsWith('${name}'))`;
  const says = name => p.js(`${row(name)}?.querySelector('.small').textContent`);
  const seen = (name, text) => p.until(`${row(name)}?.querySelector('.small').textContent.startsWith('${text}')`, `${name}: ${text}`);
  const toggle = name => p.js(`${row(name)}.click()`);
  const free = text => p.js(`![...document.querySelectorAll('.person-more button')].find(b => b.innerText === '${text}').disabled`);

  await p.resize(1180, 740);
  await crear(p, 'Mundo de los viernes');
  await p.click('Jugadores');
  await p.text('Todavía nadie');
  await p.wait(200);
  await p.shot('200-nadie-ha-jugado');
  await encender(p);
  await p.click('Amigos');
  const address = await puerto(p);
  await p.click('Jugadores');

  // Marta juega un rato, se hace una copia y después lo pierde todo.
  const visit = async (name, words) => {
    const s = await jugar(address, name);
    await seen(name, 'Jugando');
    s.write(words + '\n');
    await p.wait(100);
    s.destroy();
    await seen(name, 'Jug');
    await p.until(`!${row(name)}.querySelector('.small').textContent.startsWith('Jugando')`, name + ' se fue');
  };
  // Quien lleva el servidor jugó antes desde su otro PC, con una invitación. En este
  // podría ser quien vino de visita, así que se pregunta.
  await p.click('Amigos');
  await p.type('css:#invitar', 'Notebook');
  await p.click('Invitar');
  await p.wait(250);
  await p.click('Jugadores');
  const other = await jugar(address, 'Steve', '127.77.0.1');
  await seen('Notebook', 'Jugando');
  other.destroy();
  await p.until(`!${row('Notebook')}.querySelector('.small').textContent.startsWith('Jugando')`, 'Notebook se fue');
  const steve0 = await jugar(address, 'Steve');
  await p.click('Amigos');
  await p.text('Desde este PC entró «Steve», que también entra con la invitación de Notebook.');
  ok(!orders().includes('op Steve'), 'hasta que se diga, no manda nadie');
  await p.wait(200);
  await p.shot('200c-ya-tenia-invitacion', { full: true });
  await look('ya-tenia-invitacion', [320, 414]);
  await p.click('«Steve» soy yo');
  await p.gone('la invitación de Notebook');
  await p.wait(300);
  ok(orders().split('\n').filter(o => o === 'op Steve').length === 1, 'le da el permiso una vez');
  steve0.destroy();
  await p.click('Jugadores');
  await visit('Steve', 'hola');
  await visit('Marta', 'hola');
  // Otra cuenta en este mismo PC puede ser suya o de alguien que vino de visita.
  await p.click('Amigos');
  await p.text('Desde este PC entró «Marta», y quien es operador es «Steve».');
  await p.wait(200);
  await p.shot('200b-otra-cuenta', { full: true });
  await look('otra-cuenta', [320, 414]);
  await p.click('Copias');
  await p.click('Hacer una copia');
  await p.until(`document.querySelectorAll('.list .item').length === 1`, 'la copia');
  await p.click('Jugadores');
  await visit('Marta', 'muero');
  let marta = await jugar(address, 'Marta');
  const nico = await jugar(address, 'Nico'), steve = await jugar(address, 'Steve');
  await seen('Steve', 'Jugando');
  ok((await p.js(`${row('Steve')}.innerText`)).includes('(tú)'), 'dice cuál eres tú');
  ok((await p.js(`${row('Marta')}.innerText`)).includes('2 h 30 min en total'), 'cuánto ha jugado: ' + await p.js(`${row('Marta')}.innerText`));

  await toggle('Marta');
  await p.text('Devolverle sus cosas');
  await p.wait(250);
  await p.shot('201-jugadores');
  await look('jugadores', [320, 414, 768]);
  await p.click('Elegir copia');
  await p.text('Ahora: nivel 0, sin nada encima.');
  await p.wait(350);
  await p.shot('202-devolver');
  await p.click('Ver todo lo que llevaba');
  await p.wait(100);
  await look('devolver', [320, 414]);
  await p.click('Sacar y devolver');
  await p.until(`!document.querySelector('.dialog')`, 'devuelto', 15000);
  ok(orders().includes('kick Marta Te están devolviendo tus cosas'), 'el juego le dice por qué sale');
  await seen('Marta', 'Jugó hoy');
  await p.text('Se las devolviste hoy');

  // Se puede deshacer: lo que llevaba justo antes sale en la misma lista.
  await p.click('Elegir copia');
  await p.text('Antes de la última devolución');
  await p.key('Escape', 'Escape', 27);
  await p.until(`!document.querySelector('.dialog')`, 'cerrado');

  await toggle('Nico');
  await p.click('Echar');
  await seen('Nico', 'Jugó hoy');
  await p.click('Vetar');
  await p.text('¿Vetar a Nico?');
  await p.wait(300);
  await p.shot('203-vetar');
  await p.click('css:.dialog .btn-danger');
  await seen('Nico', 'No puede entrar');
  ok(JSON.parse(readFileSync(join(home, 'banned-players.json'), 'utf8')).some(b => b.name === 'Nico'), 'está en la lista del juego');
  await p.wait(200);
  await p.shot('204-vetado');
  await p.click('Quitar el veto');
  await seen('Nico', 'Jugó hoy');

  await toggle('Steve');
  ok(!(await p.js(`document.querySelector('.person-more').innerText`)).includes('Vetar'), 'no te puedes vetar');
  await p.text('Recuperar tus cosas');
  for (const s of [marta, nico, steve]) s.destroy();
  await seen('Steve', 'Jugaste hoy');

  await toggle('Marta');
  await apagar(p);
  await p.text('enciende antes el servidor');
  ok(!await free('Vetar') && await free('Elegir copia'), 'apagado se devuelve, pero no se veta');
  await look('jugadores-apagado', [320]);
});
