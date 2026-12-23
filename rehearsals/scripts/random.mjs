// Pulsar y escribir al azar, para encontrar lo que a nadie se le ocurre probar.
// Solo corre si se pide por su nombre. Cada semilla es una ventana, y repite más
// o menos lo mismo cada vez: los servidores van a su ritmo.
//
//   node rehearsals/run.mjs azar        ocho ventanas durante un minuto y medio
//   SEMILLAS=12,40 SEGUNDOS=200        solo esas dos, y más rato
import { spawn } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { program, run } from '../remote.mjs';
import { bajar, crear, elegir, jugar, orden, windows } from '../steps.mjs';
import { medir } from '../review.mjs';

const seeds = (process.env.SEMILLAS ?? '1,2,3,4,5,6,7,8').split(',').map(Number);
const span = 1000 * (process.env.SEGUNDOS ?? 90);

const NASTY = ['', ' ', 'a', 'Mundo de los viernes', 'W'.repeat(120), 'ñandú 🔥 日本語', '<b>hola</b>', '../../fuera', 'CON', 'a\u202eb', '"; stop',
  '0', '-5', '99999', '1e9', '3,5', 'juego-abc', 'juego-' + 'a'.repeat(82), 'stop', 'crash', 'crash limpio', 'say hola', 'jei', 'https://x.test/a?b=c'];
const PLAYERS = ['Steve', 'Marta', 'Nico', 'Alex_1234567890', 'steve'];
const WORDS = ['hola', 'muero', '/op Marta', 'Steve joined the game', 'Stopping server'];
const PICKS = ['pc/Servidores', 'pc/instances', 'pc/instances/Cursed Walking', 'Descargas', 'Descargas/modpack.zip', 'bonfire', 'no-existe.zip', 'navegador.txt'];
const WIDTHS = [[320, 640], [414, 740], [768, 900], [1180, 740], [1180, 740], [1920, 1080]];

/** Números al azar, los mismos para la misma semilla. */
const dice = seed => () => {
  seed = seed + 0x6d2b79f5 | 0;
  let t = Math.imul(seed ^ seed >>> 15, 1 | seed);
  t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
  return ((t ^ t >>> 14) >>> 0) / 2 ** 32;
};

// Lo que se puede tocar: con un diálogo o un menú abierto, solo lo suyo.
const things = `(() => {
  const top = [...document.querySelectorAll('dialog[open]')].at(-1) ?? document.querySelector('.menu') ?? document.body;
  const seen = e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden' && !e.disabled;
  window.azar = [...top.querySelectorAll('button, a[href], summary, input, select, textarea, .menu-veil')].filter(seen);
  return window.azar.map(e => [e.tagName, e.type ?? '', (e.getAttribute('aria-label') ?? e.innerText ?? '').trim().replace(/\\s+/g, ' ').slice(0, 50) || e.id || String(e.className)]);
})()`;
const place = i => `(e => {
  if (!e?.isConnected) return null;
  const at = e.type === 'checkbox' || e.type === 'radio' ? e.closest('label') ?? e : e;
  at.scrollIntoView({ block: 'nearest' });
  const r = at.getBoundingClientRect();
  return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
})(window.azar[${i}])`;
// Lo que nunca debería leer nadie. En la consola puede salir cualquier cosa, y las
// licencias están en inglés.
const leaks = `(t => [...document.querySelectorAll('.log, .dialog pre')].reduce((t, e) => t.replace(e.innerText, ''), t).match(/.{0,30}(\\bNaN\\b|\\bundefined\\b|\\bnull\\b|Some\\(|\\bNone\\b|\\bErr\\(|\\bOk\\(|\\bos error\\b|\\{[a-z_]*\\}).{0,30}/)?.[0])(
  [...document.querySelectorAll('.stage, dialog[open], .toast')].map(e => e.innerText).join('\\n'))`;
const oranges = `(top => [...top.querySelectorAll('.btn-main')].filter(e => e.checkVisibility()).map(e => e.innerText.trim()))(
  [...document.querySelectorAll('dialog[open]')].at(-1) ?? document)`;

const play = seed => async (p, ok) => {
  const random = dice(seed), one = list => list[Math.floor(random() * list.length)], chance = n => random() < n;
  const did = [], people = [], odd = new Set();
  const servers = join(p.dir, 'bonfire', 'servidores');
  // Con todo más grande, la ventana no deja que quepa menos que al 100 %.
  let size = WIDTHS.at(-3), grown = 100;
  const zoom = () => { try { return JSON.parse(readFileSync(join(p.dir, 'bonfire', 'ajustes.json'), 'utf8')).zoom ?? 100; } catch { return grown; } };
  const fit = () => { grown = zoom(); return p.resize(...size.map(n => Math.round(n * grown / 100))); };
  // Cada una de estas solo se puede pedir una vez.
  const arrivals = ['modpack.zip', 'server-pack.zip', 'Cursed Walking v3.4 Server Pack.zip', 'La torre v2.zip', 'jei-1.2.jar'];
  const favours = ['permitir', 'mods', 'voz', 'encender', 'apagar'];
  const take = list => list.splice(Math.floor(random() * list.length), 1)[0];
  const toggle = file => { const path = join(p.dir, file); existsSync(path) ? rmSync(path) : writeFileSync(path, ''); };
  const ports = () => (existsSync(servers) ? readdirSync(servers) : []).flatMap(id => {
    try { return [JSON.parse(readFileSync(join(servers, id, 'bonfire.json'), 'utf8')).port]; } catch { return []; }
  });

  const events = {
    ancho: () => { size = one(WIDTHS); return fit(); },
    escape: () => p.key('Escape', 'Escape', 27),
    enter: () => p.key('Enter', 'Enter', 13),
    tabulador: () => p.key('Tab', 'Tab', 9),
    // Vuelve como quien abre el programa otra vez: sirve aunque esté junto al reloj.
    'minimiza y vuelve': async () => {
      windows(p, 'minimizar');
      await p.wait(900);
      await new Promise(r => spawn(program, [p.dir], { stdio: 'ignore' }).on('exit', r));
      await p.wait(200);
    },
    'sin internet o con ella': () => toggle('caidos'),
    'descargas rotas o no': () => toggle('rotos'),
    'sale otra versión': () => toggle('bluemap'),
    'llega a Descargas': () => arrivals.length && bajar(p, take(arrivals)),
    'el amigo hace algo': () => favours.length && orden(p, 'amigo.txt', take(favours)),
    'alguien entra': async () => {
      const port = one(ports());
      const from = one([undefined, undefined, '127.77.0.1', '127.77.0.2']);
      // A quien no dejan entrar no le contesta nadie.
      if (port) people.push(await Promise.race([jugar('127.0.0.1:' + port, one(PLAYERS), from).catch(() => null), p.wait(600)]));
    },
    'alguien habla': () => people.filter(Boolean).forEach(s => s.writable && s.write(one(WORDS) + '\n')),
    'alguien se va': () => people.shift()?.destroy(),
  };
  const step = async () => {
    if (chance(0.12)) {
      const what = one(Object.keys(events));
      did.push(what);
      return events[what]();
    }
    const all = await p.js(things);
    if (!all.length) return p.wait(50);
    // De un diálogo se sale tarde o temprano, aunque tenga mucho que pulsar.
    if (chance(0.06)) return events.escape();
    const i = Math.floor(random() * all.length), [tag, type, name] = all[i];
    // Lo que se elegiría en la ventana de Windows.
    if (/^(Elegir|Añadir|Cambiar|Exportar|Guardar|Traer)/.test(name) && chance(0.7))
      elegir(p, join(p.dir, one(PICKS)));
    if (tag === 'SELECT') {
      did.push(`elige en «${name}»`);
      const n = random();
      return p.js(`(s => { if (!s?.isConnected) return; const all = [...s.options].filter(o => !o.disabled); s.value = all[Math.floor(${n} * all.length)]?.value; s.dispatchEvent(new Event('change', { bubbles: true })); })(window.azar[${i}])`);
    }
    const at = await p.js(place(i));
    if (!at) return;
    const right = chance(0.05), twice = chance(0.08), button = right ? 'right' : 'left';
    const typed = /^(text|search|number|textarea|url|)$/.test(type) && /INPUT|TEXTAREA/.test(tag) ? one(NASTY) : null;
    did.push(`${right ? 'clic derecho' : twice ? 'doble clic' : 'clic'} en «${name}»${typed === null ? '' : ` y escribe «${typed.slice(0, 20)}»`}`);
    const mouse = (kind, n) => p.send('Input.dispatchMouseEvent', { type: kind, ...at, button, clickCount: n });
    for (let n = 1; n <= (twice ? 2 : 1); n++) { await mouse('mousePressed', n); await mouse('mouseReleased', n); }
    if (typed !== null) {
      await p.js(`document.activeElement?.select?.()`);
      typed === '' ? await p.key('Delete', 'Delete', 46) : await p.send('Input.insertText', { text: typed });
      if (chance(0.4)) await p.key('Enter', 'Enter', 13);
    }
  };

  let steps = 0;
  try {
    await fit();
    await p.text('La isla de Marta');
    if (seed % 2) await crear(p, 'Mundo de los viernes', { kind: one(['Paper', 'Fabric', 'Original']), version: '26.3' });
    for (const end = Date.now() + span; Date.now() < end; steps++) {
      await step();
      if (existsSync(join(p.dir, 'bonfire', 'fallo.txt'))) throw new Error('se cayó');
      if (steps % 5) continue;
      if (zoom() !== grown) await fit();
      await p.wait(120);
      const seen = [await p.js(leaks), ...await p.js(medir), ...(all => all.length > 1 ? ['botones naranjas: ' + all.join(', ')] : [])(await p.js(oranges))];
      for (const what of seen.filter(Boolean)) if (!odd.has(what)) {
        odd.add(what);
        await p.shot(`azar-${seed}-${odd.size}`);
        console.log(`  ${seed}/${odd.size}: ${what} · tras ${did.slice(-4).join(' → ')}`);
      }
    }
    ok(true);
  } catch (e) {
    console.log(`semilla ${seed}, paso ${steps}:\n  ${did.slice(-14).join('\n  ')}`);
    throw e;
  } finally {
    people.forEach(s => s?.destroy());
    console.log(`semilla ${seed}: ${steps} pasos`);
  }
};

// La ventana se cortó de golpe, como si se fuera la luz: tiene que abrir con todo.
const back = async (p, ok) => {
  const servers = join(p.dir, 'bonfire', 'servidores'), guests = join(p.dir, 'bonfire', 'conexiones.json');
  const there = readdirSync(servers).filter(id => existsSync(join(servers, id, 'bonfire.json'))).length;
  const theirs = existsSync(guests) ? JSON.parse(readFileSync(guests, 'utf8')).length : 0;
  await p.wait(1500);
  const seen = await p.js(`document.querySelectorAll('.tile-open').length`);
  ok(seen === there + theirs, `al volver a abrir se ven ${seen} y hay ${there} servidores y ${theirs} de amigos`);
  ok(!existsSync(join(p.dir, 'bonfire', 'fallo.txt')), 'no se cae al volver');
};

const first = +(process.env.PUERTO ?? 9333) + 100;
await Promise.all(seeds.map(async (seed, i) => {
  const options = { name: 'azar-' + seed, port: first + i };
  const env = { ENSAYO_PC: '1', ENSAYO_PUERTOS: String(33000 + 50 * i), FALSO_ESPERA: '300' };
  await run({ ...options, env: { ...env, ENSAYO_AMIGO: String(28000 + 10 * i) } }, play(seed));
  await run({ ...options, env, fresh: false }, back);
}));
