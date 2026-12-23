// Las páginas de un servidor, a todos los anchos y con sus contrastes.
import { run } from '../remote.mjs';
import { crear, encender, jugar, puerto } from '../steps.mjs';
import { anchos } from '../review.mjs';

await run({}, async (p, ok) => {
  const look = anchos(p, ok);
  await p.resize(1180, 740);
  await crear(p, 'Mundo de los viernes');
  await p.type('css:#invitar', 'Valentina de la Cruz Montenegro');
  await p.click('Invitar');
  await p.text('juego-');
  await p.wait(550);
  await p.click('Plugins');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'plugins');
  await look('anadir', [320, 768]);
  await p.type('css:#buscar', 'voice');
  await p.until(`document.querySelectorAll('.hit').length === 1`, 'el de voz');
  await p.click('css:.hit');
  await p.until(`!document.querySelector('.dialog .btn-main').disabled && !document.querySelector('.prose').innerText.includes('Leyendo')`, 'su ficha');
  await p.wait(350);
  await look('ficha', [320]);
  await p.click('css:.dialog .btn-main');
  await p.until(`!document.querySelector('.dialog')`, 'añadido');
  await p.click('Instalados');
  await p.wait(200);
  await look('instalados', [320, 768]);
  await encender(p);
  await p.click('Amigos');
  const address = await puerto(p), people = [];
  for (const n of ['Steve', 'Marta', 'Nico', 'Alex_1234567890', 'Pau', 'Eva', 'Leo']) people.push(await jugar(address, n));
  await p.text('4 más están jugando');
  await look('amigos', [320, 414, 768, 1680, 2400]);
  const high = () => p.js(`document.querySelector('.camp').getBoundingClientRect().height`);
  ok(await high() > 200, 'con los amigos, el campamento entero');
  await p.click('Jugadores');
  await p.until(`document.querySelectorAll('.person').length === 7`, 'los siete');
  await look('siete-jugadores', [320, 1680]);
  await p.click('Copias');
  await p.wait(200);
  await look('copias', [320]);
  await p.click('Consola');
  await p.wait(200);
  await look('consola', [320, 375, 768, 1180, 1680, 2400]);
  ok(await high() < 110, 'en lo demás se encoge: ' + await high());
  await p.click('Ajustes');
  for (const [name, shots] of [['General', [320, 414]], ['Horario', [320]], ['Arranque', [320, 768]], ['server.properties', [320]]]) {
    await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`);
    await p.wait(300);
    if (name === 'Horario') { await p.click('css:.settings .switch'); await p.wait(150); }
    await look(name.toLowerCase().replace('.', '-'), shots);
  }
  people.forEach(s => s.destroy());
});
