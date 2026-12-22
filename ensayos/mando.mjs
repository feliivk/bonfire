// Un mando a distancia para la ventana de ensayo: la abre, la maneja por el
// puerto de depuración de WebView2 y hace capturas.
import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { constants, setPriority } from 'node:os';
import { basename, join, resolve } from 'node:path';

// Quien use el PC mientras tanto va primero. Lo heredan los programas que se abran.
setPriority(constants.priority.PRIORITY_BELOW_NORMAL);

/** La raíz del proyecto, y donde Cargo deja los programas. */
export const root = resolve(import.meta.dirname, '..');
export const target = resolve(process.env.CARGO_TARGET_DIR ?? join(root, 'target'));
/** Donde quedan los servidores inventados y las capturas. */
export const out = join(target, 'ensayos');
export const program = join(target, 'debug', 'examples', 'ensayo.exe');
const own = basename(process.argv[1], '.mjs');
export const wait = ms => new Promise(r => setTimeout(r, ms));

export async function open({ name = own, port = +(process.env.PUERTO ?? 9333), fresh = true, env = {}, exe = program, args } = {}) {
  const dir = join(out, name);
  if (fresh) rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  const app = spawn(exe, args ?? [dir], {
    env: { ...process.env, ENSAYO_NAVEGADOR: `--remote-debugging-port=${port} --disable-backgrounding-occluded-windows --disable-renderer-backgrounding`, ...env },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let log = '';
  app.stdout.on('data', d => log += d);
  app.stderr.on('data', d => log += d);
  let ended = false;
  app.on('exit', code => { ended = true; log += `\n[salió con ${code}]`; });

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
  if (!first) { app.kill(); throw new Error('no abrió: ' + log); }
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
    setTimeout(() => { if (asks.delete(id)) j(new Error('sin respuesta: ' + method)); }, 15000);
  });
  const listen = async () => {
    ws.onmessage = hear;
    for (const part of ['Runtime', 'Log', 'Page']) await send(part + '.enable');
  };
  await listen();
  // Cuando el programa se cierra y abre otro en su lugar, hay que seguirle.
  const follow = async () => {
    // El segundo relevo ya no es hijo de este guion: se sabe por su puerta.
    const open = () => fetch(`http://127.0.0.1:${port}/json`).then(() => true, () => false);
    for (let i = 0; i < 300 && (ended ? await open() : true); i++) await wait(50);
    const next = await page(150);
    if (!next) throw new Error('no volvió a abrir: ' + log);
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
  // Busca por texto visible o por selector.
  const find = `(q => { const seen = e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden';
    const all = [...document.querySelectorAll(q.startsWith('css:') ? q.slice(4) : 'button, a, label, summary, [role=switch], option')].filter(seen);
    if (q.startsWith('css:')) return all[0];
    const t = e => (e.getAttribute('aria-label') ?? '') + '|' + e.innerText.trim().replace(/\\s+/g, ' ');
    return all.find(e => t(e).split('|').includes(q)) ?? all.find(e => t(e).includes(q)); })`;
  const until = async (code, what = code, ms = 12000) => {
    const end = Date.now() + ms;
    while (Date.now() < end) { if (await js(code)) return; await wait(60); }
    throw new Error('no llegó: ' + what + '\n' + (await js(`[...document.querySelectorAll('main, dialog[open], .toast')].map(e => e.innerText).join('\\n---\\n').replace(/\\n+/g, ' | ')`)).slice(0, 700));
  };
  // La ventana está fuera de la pantalla, pero los menús, las listas y los globos de
  // ayuda salen siempre dentro, encima de lo que esté haciendo quien use el PC. Y los
  // enlaces que no pasen por `ui::Link` le abrirían el navegador: son un error.
  const shut = async () => {
    await until('!!window.interpreter', 'la página');
    await js(`(() => {
      const stop = Event.prototype.stopImmediatePropagation, quiet = e => e.isTrusted && e.preventDefault();
      Event.prototype.stopImmediatePropagation = function () { if (this.type === 'contextmenu') quiet(this); stop.call(this); };
      addEventListener('contextmenu', quiet, true);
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
        if (link) { e.preventDefault(); console.error('enlace que no pasa por ui::Link: ' + link.href); }
      };
    })()`);
  };
  await shut();
  const text = (t, ms) => until(`document.body?.innerText.includes(${JSON.stringify(t)})`, `texto «${t}»`, ms);
  const gone = (t, ms) => until(`!document.body?.innerText.includes(${JSON.stringify(t)})`, `que se vaya «${t}»`, ms);
  // Un enlace partido en dos renglones no está en el medio de su caja: el primero.
  const at = async q => {
    await until(`!!${find}(${JSON.stringify(q)})`, 'elemento ' + q);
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
    await until(`!!document.querySelector(${JSON.stringify(q + ' option[value="' + value + '"]')})`, 'opción ' + value);
    await js(`(s => { s.value = ${JSON.stringify(value)}; s.dispatchEvent(new Event('change', { bubbles: true })); })(document.querySelector(${JSON.stringify(q)}))`);
    await wait(150);
  };
  const type = async (q, value) => {
    await click(q);
    await js(`(e => { e.focus(); e.select?.(); })(${find}(${JSON.stringify(q)}))`);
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
  const shots = join(out, 'capturas');
  mkdirSync(shots, { recursive: true });
  const shot = async (file, { full = false } = {}) => {
    // La página se desplaza dentro de .stage: para verla entera se alarga la ventana.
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
  // La página se cae, como si Windows se quedara sin memoria. Ya no contesta.
  const crash = () => { send('Page.crash').catch(() => {}); };
  const close = async () => {
    try { ws.close(); } catch {}
    if (!ended) { try { execFileSync('taskkill', ['/PID', String(app.pid), '/T', '/F'], { stdio: 'ignore' }); } catch {} }
    for (let i = 0; i < 40 && !ended; i++) await wait(50);
  };
  return { dir, app, js, send, until, text, gone, press, click, right, hover, choose, type, key, resize, shot, crash, close, follow, errors, wait, log: () => log, ended: () => ended };
}

/** Corre pasos, cuenta los que pasan y siempre cierra la ventana. */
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
    try { console.log('captura: ' + await page?.shot(name + '-fallo')); } catch {}
  } finally {
    if (page) {
      if (page.errors.length) console.log('errores de la página:', [...new Set(page.errors)].slice(0, 8));
      const log = page.log().trim();
      // De una caída importa el principio: lo demás es por dónde pasó.
      const fall = log.match(/^thread .* panicked at[\s\S]{0,600}/m)?.[0];
      if (log) console.log('salida del programa:', fall ?? log.slice(-1200));
      await page.close();
    }
  }
  console.log(`${name}: ${good} bien, ${bad} mal, ${((Date.now() - start) / 1000).toFixed(1)} s`);
  if (bad) process.exitCode = 1;
}
