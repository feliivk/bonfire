// Los ajustes del programa: se llega desde el engranaje, se guardan al tocarlos
// y siguen ahí al volver a abrir.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { contesta, crear, encender, windows } from '../steps.mjs';
import { anchos } from '../review.mjs';

const saved = p => { try { return JSON.parse(readFileSync(join(p.dir, 'bonfire/ajustes.json'), 'utf8')); } catch { return {}; } };
const seen = (p, yes) => p.until(`document.visibilityState === '${yes ? 'visible' : 'hidden'}'`, yes ? 'que vuelva' : 'que se esconda');
const gear = 'css:.camp-head [aria-label="Ajustes"]';
const ended = async p => { for (let i = 0; i < 300 && !p.ended(); i++) await p.wait(50); return p.ended(); };
/** Lo que mide un píxel del dibujo, en puntos de la pantalla. */
const pixel = `(() => { const land = document.querySelector('.camp-land'); return land.getBoundingClientRect().width / 960 * devicePixelRatio; })()`;
const whole = n => Math.abs(n - Math.round(n)) < 0.02;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await p.text('Juega con tus amigos sin tocar el router.');
  ok(await p.js(`(r => r.right > innerWidth - 80 && r.top < 80)(document.querySelector('.camp-head .btn-icon').getBoundingClientRect())`), 'el engranaje está arriba a la derecha');
  await p.shot('180-bienvenida', { full: true });
  await anchos(p, ok)('bienvenida-ajustes', [320, 375, 414, 768]);
  await p.click(gear);
  await p.text('Al cerrarla');
  await p.text('Libre en el disco');
  await p.shot('181-ajustes-app', { full: true });
  await anchos(p, ok)('ajustes-app', [320, 375, 414, 768, 1180, 1920, 3840]);
  await p.resize(1180, 740);

  // El tamaño: todo crece, y los píxeles del dibujo siguen siendo enteros.
  const before = await p.js('devicePixelRatio');
  for (const size of ['90 %', '150 %', '125 %']) {
    await p.click(size);
    await p.until(`Math.abs(devicePixelRatio - ${before * parseInt(size) / 100}) < 0.01`, 'el tamaño ' + size);
    await p.wait(150);
    const n = await p.js(pixel);
    ok(whole(n), `con ${size} un píxel del dibujo mide ${n} puntos`);
  }
  ok(saved(p).zoom === 125, 'se guarda el tamaño');
  await p.shot('182-ajustes-grande');

  await p.click('Dibujos en movimiento');
  await p.until(`getComputedStyle(document.querySelector('.spark div')).animationName === 'none'`, 'el fuego quieto');
  ok(saved(p).fire_moves === false, 'se guarda el fuego quieto');

  await p.click('Que no se duerma');
  await p.wait(200);
  ok(saved(p).stay_awake === false, 'se guarda que el PC pueda dormirse');
  await p.click('Que no se duerma');
  await p.wait(200);
  ok(saved(p).stay_awake !== false, 'y que no');

  await p.click('Abrir al encender el PC');
  await p.until(`[...document.querySelectorAll('.setting')].some(s => s.innerText.startsWith('Abrir al encender el PC') && s.querySelector('.switch').checked)`, 'el interruptor puesto');
  ok(existsSync(join(p.dir, 'Inicio/bonfire.lnk')), 'deja el acceso donde Windows lo abre');
  await p.click('Abrir al encender el PC');
  await p.wait(200);
  ok(!existsSync(join(p.dir, 'Inicio/bonfire.lnk')), 'y lo quita');

  await p.click('Buscar una nueva');
  await p.text('No hay una versión más nueva');
  await p.key('Escape', 'Escape', 27);
  await p.gone('No hay una versión más nueva');
  await p.click('css:[aria-label="Cerrar los ajustes"]');
  await p.text('Juega con tus amigos sin tocar el router.');
});

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.text('Juega con tus amigos sin tocar el router.');
  ok(await p.js(`getComputedStyle(document.querySelector('.spark div')).animationName === 'none'`), 'sigue quieto al volver a abrir');
  const n = await p.js(pixel);
  ok(whole(n), `y el tamaño también: un píxel mide ${n} puntos`);
  await crear(p, 'Mundo de los viernes');
  await encender(p);

  // Desde la pregunta también se elige para siempre.
  windows(p, 'cerrar');
  await p.text('¿Cerrar bonfire?');
  await p.wait(300);
  await p.shot('183-cerrar-siempre');
  await anchos(p, ok)('cerrar-siempre', [320, 414]);
  await p.resize(1180, 740);
  await p.click('Hacer siempre lo que elija ahora');
  await p.click('Esconder');
  await seen(p, false);
  ok(saved(p).on_close === 'hide', 'recuerda que se esconda');
  windows(p, 'menu 1000');
  await seen(p, true);

  windows(p, 'cerrar');
  await seen(p, false);
  windows(p, 'menu 1004');
  await seen(p, true);
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'la segunda vez se esconde sin preguntar');

  await p.click('css:.place-home');
  await p.shot('184-portada-ajustes');
  await p.click(gear);
  ok(await p.js(`document.querySelector('.segments input:checked').parentElement.innerText`) === 'Esconder', 'y los ajustes lo enseñan');

  // Al minimizar va a la barra de tareas, y junto al reloj si se prefiere.
  ok(await contesta(p, 'minimizar') === 'barra', 'se minimiza como siempre');
  windows(p, 'restaurar');
  await seen(p, true);
  await p.click('Junto al reloj');
  await p.wait(200);
  ok(saved(p).minimize_to_tray === true, 'recuerda que se minimice junto al reloj');
  ok(await contesta(p, 'minimizar') === 'reloj', 'y desde entonces va ahí');
  windows(p, 'menu 1008');
  await seen(p, true);
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'sin preguntar nada');

  await p.click('Apagar');
  await p.wait(200);
  windows(p, 'cerrar');
  ok(await ended(p), 'con «Apagar» se apaga y se cierra solo');
});
