// Invitar, encender, que entre gente, la consola y apagar.
import { run } from '../mando.mjs';
import { crear, jugar, puerto } from '../pasos.mjs';

await run({ env: { FALSO_ESPERA: '900' } }, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Mundo de los viernes');
  await p.type('css:#invitar', 'Ana');
  await p.click('Invitar');
  await p.text('juego-');
  await p.wait(200);
  await p.shot('10-invitar');
  ok(/^juego-[a-z2-7]{82}$/.test(await p.js(`document.querySelector('.code').innerText.trim()`)), 'el código tiene su forma');
  await p.click('css:.friend-row');
  for (const n of ['Luis', 'Valentina de la Cruz']) { await p.type('css:#invitar', n); await p.click('Invitar'); await p.wait(250); }
  await p.click('css:.camp-head .btn-main');
  await p.until(`document.querySelector('.camp').dataset.light === 'low'`);
  await p.wait(500);
  await p.shot('11-encendiendo');
  await p.until(`document.querySelector('.camp').dataset.light === 'high'`);
  const address = await puerto(p), people = [];
  for (const n of ['Steve', 'Marta', 'Nico', 'Alex_1234567890']) people.push(await jugar(address, n));
  await p.text('están jugando');
  await p.wait(1200);
  await p.shot('12-jugando', { full: true });
  await p.click('Apagar');
  await p.text('¿Apagar con gente jugando?');
  await p.wait(450);
  await p.shot('13-pregunta');
  await p.click('Cancelar');
  await p.gone('¿Apagar con gente jugando?');
  await p.click('Consola');
  await p.text('For help');
  await p.type('css:.order input', 'time set day');
  await p.key('Enter', 'Enter', 13);
  await p.text('Unknown or incomplete');
  ok(await p.js(`document.querySelector('.order input').value`) === '', 'la orden se vacía al enviarla');
  await p.key('ArrowUp', 'ArrowUp', 38);
  ok(await p.js(`document.querySelector('.order input').value`) === 'time set day', 'la flecha trae la orden anterior');
  await p.shot('14-consola');
  await p.click('Servidores');
  await p.wait(400);
  await p.shot('15-inicio-con-gente');
  ok(await p.js(`document.querySelectorAll('.tile .camper').length`) === 2, 'en su fogata pequeña se sientan dos');
  people.forEach(s => s.destroy());
});
