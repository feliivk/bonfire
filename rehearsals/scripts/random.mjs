// Clicking and typing at random, to find what nobody thinks of testing. It only runs if asked for
// by name. Each seed is a window, and repeats more or less the same every time: the servers go at
// their own pace.
//
//     node rehearsals/run.mjs random       eight windows for a minute and a half
//     SEEDS=12,40 SECONDS=200              only those two, and for longer
import { spawn } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { program, run } from '../remote.mjs';
import { arrive, make, pick, joinGame, tell, windows } from '../steps.mjs';
import { measure } from '../review.mjs';

const seeds = (process.env.SEEDS ?? '1,2,3,4,5,6,7,8').split(',').map(Number);
const span = 1000 * (process.env.SECONDS ?? 90);

const NASTY = ['', ' ', 'a', 'Friday world', 'W'.repeat(120), 'ñandú 🔥 日本語', '<b>hello</b>', '../../outside', 'CON', 'a\u202eb', '"; stop',
  '0', '-5', '99999', '1e9', '3,5', 'juego-abc', 'juego-' + 'a'.repeat(82), 'stop', 'crash', 'crash clean', 'say hello', 'jei', 'https://x.test/a?b=c'];
const PLAYERS = ['Steve', 'Marta', 'Nico', 'Alex_1234567890', 'steve'];
const WORDS = ['hello', 'die', '/op Marta', 'Steve joined the game', 'Stopping server'];
const PICKS = ['pc/Servers', 'pc/instances', 'pc/instances/Cursed Walking', 'Downloads', 'Downloads/modpack.zip', 'bonfire', 'does-not-exist.zip', 'browser.txt'];
const WIDTHS = [[320, 640], [414, 740], [768, 900], [1180, 740], [1180, 740], [1920, 1080]];

/** Random numbers, the same for the same seed. */
const dice = seed => () => {
  seed = seed + 0x6d2b79f5 | 0;
  let t = Math.imul(seed ^ seed >>> 15, 1 | seed);
  t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
  return ((t ^ t >>> 14) >>> 0) / 2 ** 32;
};

// What can be touched: with a dialog or a menu open, only what is in it.
const things = `(() => {
  const top = [...document.querySelectorAll('dialog[open]')].at(-1) ?? document.querySelector('.menu') ?? document.body;
  const seen = e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden' && !e.disabled;
  window.things = [...top.querySelectorAll('button, a[href], summary, input, select, textarea, .menu-veil')].filter(seen);
  return window.things.map(e => [e.tagName, e.type ?? '', (e.getAttribute('aria-label') ?? e.innerText ?? '').trim().replace(/\\s+/g, ' ').slice(0, 50) || e.id || String(e.className)]);
})()`;
const place = i => `(e => {
  if (!e?.isConnected) return null;
  const at = e.type === 'checkbox' || e.type === 'radio' ? e.closest('label') ?? e : e;
  at.scrollIntoView({ block: 'nearest' });
  const r = at.getBoundingClientRect();
  return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
})(window.things[${i}])`;
// What nobody should ever read. Anything can show up in the console, and the licenses are in
// English.
const leaks = `(t => [...document.querySelectorAll('.log, .dialog pre')].reduce((t, e) => t.replace(e.innerText, ''), t).match(/.{0,30}(\\bNaN\\b|\\bundefined\\b|\\bnull\\b|Some\\(|\\bNone\\b|\\bErr\\(|\\bOk\\(|\\bos error\\b|\\{[a-z_]*\\}).{0,30}/)?.[0])(
  [...document.querySelectorAll('.stage, dialog[open], .toast')].map(e => e.innerText).join('\\n'))`;
const oranges = `(top => [...top.querySelectorAll('.btn-main')].filter(e => e.checkVisibility()).map(e => e.innerText.trim()))(
  [...document.querySelectorAll('dialog[open]')].at(-1) ?? document)`;

const play = seed => async (p, ok) => {
  const random = dice(seed), one = list => list[Math.floor(random() * list.length)], chance = n => random() < n;
  const did = [], people = [], odd = new Set();
  const servers = join(p.dir, 'bonfire', 'servidores');
  // With everything larger, the window does not let less fit than at 100 %.
  let size = WIDTHS.at(-3), grown = 100;
  const zoom = () => { try { return JSON.parse(readFileSync(join(p.dir, 'bonfire', 'ajustes.json'), 'utf8')).zoom ?? 100; } catch { return grown; } };
  const fit = () => { grown = zoom(); return p.resize(...size.map(n => Math.round(n * grown / 100))); };
  // Each of these can only be requested once.
  const arrivals = ['modpack.zip', 'server-pack.zip', 'Cursed Walking v3.4 Server Pack.zip', 'The tower v2.zip', 'jei-1.2.jar'];
  const favours = ['allow', 'mods', 'voice', 'turn on', 'turn off'];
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
    // Comes back like someone opening the program again: it works even if it is next to the clock.
    'minimizes and comes back': async () => {
      windows(p, 'minimize');
      await p.wait(900);
      await new Promise(r => spawn(program, [p.dir], { stdio: 'ignore' }).on('exit', r));
      await p.wait(200);
    },
    'without internet or with it': () => toggle('down'),
    'downloads broken or not': () => toggle('broken'),
    'another version comes out': () => toggle('bluemap'),
    'something arrives in Downloads': () => arrivals.length && arrive(p, take(arrivals)),
    'the friend does something': () => favours.length && tell(p, 'friend.txt', take(favours)),
    'someone joins': async () => {
      const port = one(ports());
      const from = one([undefined, undefined, '127.77.0.1', '127.77.0.2']);
      // Nobody answers whoever is not let in.
      if (port) people.push(await Promise.race([joinGame('127.0.0.1:' + port, one(PLAYERS), from).catch(() => null), p.wait(600)]));
    },
    'someone talks': () => people.filter(Boolean).forEach(s => s.writable && s.write(one(WORDS) + '\n')),
    'someone leaves': () => people.shift()?.destroy(),
  };
  const step = async () => {
    if (chance(0.12)) {
      const what = one(Object.keys(events));
      did.push(what);
      return events[what]();
    }
    const all = await p.js(things);
    if (!all.length) return p.wait(50);
    // A dialog is left sooner or later, even if it has a lot to click.
    if (chance(0.06)) return events.escape();
    const i = Math.floor(random() * all.length), [tag, type, name] = all[i];
    // What would be chosen in the Windows window.
    if (/^(Choose|Add|Change|Export|Save|Open)/.test(name) && chance(0.7))
      pick(p, join(p.dir, one(PICKS)));
    if (tag === 'SELECT') {
      did.push(`chooses in “${name}”`);
      const n = random();
      return p.js(`(s => { if (!s?.isConnected) return; const all = [...s.options].filter(o => !o.disabled); s.value = all[Math.floor(${n} * all.length)]?.value; s.dispatchEvent(new Event('change', { bubbles: true })); })(window.things[${i}])`);
    }
    const at = await p.js(place(i));
    if (!at) return;
    const right = chance(0.05), twice = chance(0.08), button = right ? 'right' : 'left';
    const typed = /^(text|search|number|textarea|url|)$/.test(type) && /INPUT|TEXTAREA/.test(tag) ? one(NASTY) : null;
    did.push(`${right ? 'right click' : twice ? 'double click' : 'click'} in “${name}”${typed === null ? '' : ` and types “${typed.slice(0, 20)}”`}`);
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
    await p.text('Isle of Marta');
    if (seed % 2) await make(p, 'Friday world', { kind: one(['Paper', 'Fabric', 'Vanilla']), version: '26.3' });
    for (const end = Date.now() + span; Date.now() < end; steps++) {
      await step();
      if (existsSync(join(p.dir, 'bonfire', 'fallo.txt'))) throw new Error('it crashed');
      if (steps % 5) continue;
      if (zoom() !== grown) await fit();
      await p.wait(120);
      const seen = [await p.js(leaks), ...await p.js(measure), ...(all => all.length > 1 ? ['orange buttons: ' + all.join(', ')] : [])(await p.js(oranges))];
      for (const what of seen.filter(Boolean)) if (!odd.has(what)) {
        odd.add(what);
        await p.shot(`random-${seed}-${odd.size}`);
        console.log(`  ${seed}/${odd.size}: ${what} · after ${did.slice(-4).join(' → ')}`);
      }
    }
    ok(true);
  } catch (e) {
    console.log(`seed ${seed}, step ${steps}:\n  ${did.slice(-14).join('\n  ')}`);
    throw e;
  } finally {
    people.forEach(s => s?.destroy());
    console.log(`seed ${seed}: ${steps} steps`);
  }
};

// The window was cut off abruptly, as if the power went out: it has to open with everything.
const back = async (p, ok) => {
  const servers = join(p.dir, 'bonfire', 'servidores'), guests = join(p.dir, 'bonfire', 'conexiones.json');
  const there = readdirSync(servers).filter(id => existsSync(join(servers, id, 'bonfire.json'))).length;
  const theirs = existsSync(guests) ? JSON.parse(readFileSync(guests, 'utf8')).length : 0;
  await p.wait(1500);
  const seen = await p.js(`document.querySelectorAll('.tile-open').length`);
  ok(seen === there + theirs, `on opening again there are ${seen} shown and there are ${there} servers and ${theirs} from friends`);
  ok(!existsSync(join(p.dir, 'bonfire', 'fallo.txt')), 'it does not crash on coming back');
};

const first = +(process.env.PORT ?? 9333) + 100;
await Promise.all(seeds.map(async (seed, i) => {
  const options = { name: 'random-' + seed, port: first + i };
  const env = { REHEARSAL_PC: '1', REHEARSAL_PORTS: String(33000 + 50 * i), FAKE_WAIT: '300' };
  await run({ ...options, env: { ...env, REHEARSAL_FRIEND: String(28000 + 10 * i) } }, play(seed));
  await run({ ...options, env, fresh: false }, back);
}));
