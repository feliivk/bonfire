// A remote control for the rehearsal window: it opens it, drives it through WebView2's debugging
// port and takes screenshots.
import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { constants, setPriority } from 'node:os';
import { basename, join, resolve } from 'node:path';

// Whoever is using the PC meanwhile comes first. The programs that get opened inherit it.
setPriority(constants.priority.PRIORITY_BELOW_NORMAL);

/** The project root, and where Cargo leaves the programs. */
export const root = resolve(import.meta.dirname, '..');
export const target = resolve(process.env.CARGO_TARGET_DIR ?? join(root, 'target'));
/** Where the made-up servers and the screenshots end up. */
export const out = join(target, 'rehearsals');
export const program = join(target, 'debug', 'examples', 'rehearsal.exe');
// The scripts look for what the window says in English. With `REHEARSAL_LANGUAGE=de` it opens in
// another language, and `say` translates what they look for the same way the window does.
const LANGUAGE = process.env.REHEARSAL_LANGUAGE ?? 'en-US', foreign = LANGUAGE !== 'en-US';
const own = basename(process.argv[1], '.mjs') + (foreign ? '-' + LANGUAGE : '');
const said = (foreign ? [LANGUAGE, ...(LANGUAGE === 'es-ES' ? ['es-419'] : [])] : []).flatMap(code => {
  const text = readFileSync(join(root, 'i18n', 'locales', code + '.po'), 'utf8');
  return [...text.matchAll(/^msgid (".+")\nmsgstr (".+")$/gm)].map(([, id, other]) => [JSON.parse(id), JSON.parse(other)]);
});
const HOLE = /\{[^}]*\}/;
/** A text of a script in the language of the window. It can be only the beginning of what is seen. */
export function say(q) {
  if (!foreign || q.startsWith('css:')) return q;
  const [, other] = said.find(([id]) => id === q) ?? said.find(([id]) => id.split(HOLE).some(part => part.trim().startsWith(q))) ?? [q, q];
  return other.split(HOLE).sort((a, b) => b.length - a.length)[0].trim();
}
export const wait = ms => new Promise(r => setTimeout(r, ms));

export async function open({ name = own, port = +(process.env.PORT ?? 9333), fresh = true, env = {}, exe = program, args } = {}) {
  const dir = join(out, name);
  if (fresh) rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  const app = spawn(exe, args ?? [dir], {
    env: { ...process.env, REHEARSAL_BROWSER: `--remote-debugging-port=${port} --disable-backgrounding-occluded-windows --disable-renderer-backgrounding`, ...env },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let log = '';
  app.stdout.on('data', d => log += d);
  app.stderr.on('data', d => log += d);
  let ended = false;
  app.on('exit', code => { ended = true; log += `\n[exited with ${code}]`; });

  const page = async tries => {
    for (let i = 0; i < tries; i++) {
      try {
        const found = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(t => t.type === 'page');
        if (found) return found;
      } catch {}
      await wait(100);
    }
  };
  const first = await page(150);
  if (!first) { app.kill(); throw new Error('did not open: ' + log); }
  let ws = new WebSocket(first.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let next = 1;
  const asks = new Map(), errors = [];
  const hear = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) { const a = asks.get(m.id); asks.delete(m.id); m.error ? a.j(new Error(m.error.message)) : a.r(m.result); }
    else if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
    else if (m.method === 'Runtime.consoleAPICalled' && ['error', 'warning'].includes(m.params.type)) errors.push(m.params.args.map(a => a.value ?? a.description).join(' '));
    else if (m.method === 'Log.entryAdded' && m.params.entry.level === 'error') errors.push(m.params.entry.text + ' ' + (m.params.entry.url ?? ''));
  };
  const send = (method, params = {}) => new Promise((r, j) => {
    const id = next++;
    asks.set(id, { r, j });
    ws.send(JSON.stringify({ id, method, params }));
    setTimeout(() => { if (asks.delete(id)) j(new Error('no answer: ' + method)); }, 15000);
  });
  const listen = async () => {
    ws.onmessage = hear;
    for (const part of ['Runtime', 'Log', 'Page']) await send(part + '.enable');
  };
  await listen();
  // When the program closes and opens another in its place, it has to be followed.
  const follow = async () => {
    // The second replacement is no longer a child of this script: it is known by its port.
    const open = () => fetch(`http://127.0.0.1:${port}/json`).then(() => true, () => false);
    for (let i = 0; i < 300 && (ended ? await open() : true); i++) await wait(50);
    const next = await page(150);
    if (!next) throw new Error('did not open again: ' + log);
    ws = new WebSocket(next.webSocketDebuggerUrl);
    await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
    await listen();
    await shut();
  };

  const js = async code => {
    const r = await send('Runtime.evaluate', { expression: code, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result.value;
  };
  // Searches by visible text or by selector.
  const find = `(q => { const seen = e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden';
    const all = [...document.querySelectorAll(q.startsWith('css:') ? q.slice(4) : 'button, a, label, summary, [role=switch], option')].filter(seen);
    if (q.startsWith('css:')) return all[0];
    const t = e => (e.getAttribute('aria-label') ?? '') + '|' + e.innerText.trim().replace(/\\s+/g, ' ');
    return all.find(e => t(e).split('|').includes(q)) ?? all.find(e => t(e).includes(q)); })`;
  const until = async (code, what = code, ms = 12000) => {
    const end = Date.now() + ms;
    while (Date.now() < end) { if (await js(code)) return; await wait(60); }
    throw new Error('never came: ' + what + '\n' + (await js(`[...document.querySelectorAll('main, dialog[open], .toast')].map(e => e.innerText).join('\\n---\\n').replace(/\\n+/g, ' | ')`)).slice(0, 700));
  };
  // The window is off screen, but lists and tooltips always come up inside it, on top of whatever
  // the person using the PC is doing. The right-button menu is stopped by `rehearsal.rs`. And links
  // that do not go through `ui::Link` would open their browser: they are an error.
  const shut = async () => {
    await until('!!window.interpreter', 'the page');
    await js(`(() => {
      const quiet = e => e.isTrusted && e.preventDefault();
      addEventListener('mousedown', e => e.target.closest('select') && quiet(e), true);
      addEventListener('keydown', e => e.target.closest('select, [type=time]') && e.key !== 'Tab' && !/^[0-9]$/.test(e.key) && quiet(e), true);
      const style = document.createElement('style');
      style.textContent = '::-webkit-calendar-picker-indicator { pointer-events: none }';
      document.head.append(style);
      const tidy = () => {
        for (const e of document.querySelectorAll('[title]:not([title=""])')) e.title = '';
        for (const e of document.querySelectorAll('input[list]')) e.removeAttribute('list');
      };
      new MutationObserver(tidy).observe(document, { childList: true, subtree: true, attributeFilter: ['title', 'list'] });
      tidy();
      window.interpreter.handleClickNavigate = (e, at) => {
        const link = at.closest('a');
        if (link) { e.preventDefault(); console.error('a link that does not go through ui::Link: ' + link.href); }
      };
    })()`);
  };
  await shut();
  const text = (t, ms) => until(`document.body?.innerText.includes(${JSON.stringify(say(t))})`, `text “${say(t)}”`, ms);
  const gone = (t, ms) => until(`!document.body?.innerText.includes(${JSON.stringify(say(t))})`, `gone: “${say(t)}”`, ms);
  // A link split over two lines is not in the middle of its box: the first one.
  const at = async english => {
    const q = say(english);
    await until(`!!${find}(${JSON.stringify(q)})`, 'element ' + q);
    return js(`(e => { e.scrollIntoView({ block: 'nearest' }); const r = e.getClientRects()[0]; return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })(${find}(${JSON.stringify(q)}))`);
  };
  const mouse = (type, p, extra = {}) => send('Input.dispatchMouseEvent', { type, ...p, ...extra });
  const hover = async q => mouse('mouseMoved', await at(q));
  const press = async (q, button) => {
    const p = await at(q);
    await mouse('mouseMoved', p);
    await mouse('mousePressed', p, { button, clickCount: 1 });
    await mouse('mouseReleased', p, { button, clickCount: 1 });
    await wait(120);
  };
  const click = q => press(q, 'left'), right = q => press(q, 'right');
  const key = async (k, code = k, vk = 0, modifiers = 0) => {
    for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', { type, key: k, code, windowsVirtualKeyCode: vk, modifiers, ...(k === 'Enter' && type === 'keyDown' ? { text: '\r' } : {}) });
    await wait(40);
  };
  const choose = async (q, value) => {
    await until(`!!document.querySelector(${JSON.stringify(q + ' option[value="' + value + '"]')})`, 'option ' + value);
    await js(`(s => { s.value = ${JSON.stringify(value)}; s.dispatchEvent(new Event('change', { bubbles: true })); })(document.querySelector(${JSON.stringify(q)}))`);
    await wait(150);
  };
  const type = async (q, value) => {
    await click(q);
    await js(`(e => { e.focus(); e.select?.(); })(${find}(${JSON.stringify(say(q))}))`);
    if (value === '') await key('Delete', 'Delete', 46); else await send('Input.insertText', { text: value });
    await wait(80);
  };
  let size = null;
  const resize = async (width, height, scale = 1) => {
    size = width ? { width, height, scale } : null;
    if (width) await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: scale, mobile: false });
    else await send('Emulation.clearDeviceMetricsOverride');
    await wait(90);
  };
  const shots = join(out, 'shots', foreign ? LANGUAGE : '');
  mkdirSync(shots, { recursive: true });
  const shot = async (file, { full = false } = {}) => {
    // The page scrolls inside .stage: to see it whole the window is made taller.
    if (full) {
      const more = await js(`(e => e.scrollHeight - e.clientHeight)(document.querySelector('.stage'))`);
      const now = size ?? await js('({ width: innerWidth, height: innerHeight, scale: devicePixelRatio })');
      if (more > 0) await send('Emulation.setDeviceMetricsOverride', { width: now.width, height: Math.min(now.height + more, 5000), deviceScaleFactor: now.scale ?? 1, mobile: false });
      await wait(250);
    }
    const { data } = await send('Page.captureScreenshot', { format: 'png' });
    const path = join(shots, file + '.png');
    writeFileSync(path, Buffer.from(data, 'base64'));
    if (full) await resize(size?.width, size?.height, size?.scale);
    return path;
  };
  // The page crashes, as if Windows ran out of memory. It no longer answers.
  const crash = () => { send('Page.crash').catch(() => {}); };
  const close = async () => {
    try { ws.close(); } catch {}
    if (!ended) { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch {} }
    for (let i = 0; i < 40 && !ended; i++) await wait(50);
  };
  return { dir, app, js, send, until, text, gone, press, click, right, hover, choose, type, key, resize, shot, crash, close, follow, errors, wait, log: () => log, ended: () => ended };
}

/** Runs steps, counts the ones that pass and always closes the window. */
export async function run(options, steps) {
  const start = Date.now(), name = options.name ?? own;
  let page, good = 0, bad = 0;
  const ok = (cond, what) => { cond ? good++ : (bad++, console.log('✗ ' + what)); };
  try {
    page = await open(options);
    await steps(page, ok);
  } catch (e) {
    bad++;
    console.log('✗ ' + (e.stack ?? e).toString().slice(0, 1500));
    try { console.log('screenshot: ' + await page?.shot(name + '-failed')); } catch {}
  } finally {
    if (page) {
      if (page.errors.length) console.log('errors on the page:', [...new Set(page.errors)].slice(0, 8));
      const log = page.log().trim();
      // Of a crash, the beginning matters: the rest is where it went through.
      const fall = log.match(/^thread .* panicked at[\s\S]{0,600}/m)?.[0];
      if (log) console.log('output of the program:', fall ?? log.slice(-1200));
      await page.close();
    }
  }
  console.log(`${name}: ${good} passed, ${bad} failed, ${((Date.now() - start) / 1000).toFixed(1)} s`);
  if (bad) process.exitCode = 1;
}
