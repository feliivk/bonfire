// Lo que repiten varios guiones.
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import net from 'node:net';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';

export const state = `document.querySelector('.camp-name .status span')?.textContent`;

/** Espera a que el servidor abierto esté apagado y listo. */
export const apagado = (p, what = 'apagado') => p.until(`${state} === 'Apagado'`, what, 20000);

export async function crear(p, name, { flame = 'brasa', land, kind = 'Paper', template, version } = {}) {
  await p.click('Crear servidor');
  await p.text('Descarga de');
  await p.type('css:#nombre', name);
  await p.click(`css:.create [data-flame=${flame}] input`);
  if (land) await p.click(`css:.lands [data-land=${land}] input`);
  if (template) await p.click(template);
  await p.click(kind);
  await p.wait(150);
  if (version) await p.choose('#version', version);
  await p.text('Descarga de');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await apagado(p, 'instalado');
}

// El botón grande tarda medio segundo en volver a hacer caso, para que un doble
// clic no encienda y apague.
export async function encender(p) {
  await p.click('css:.camp-head .btn-main');
  await p.until(`document.querySelector('.camp').dataset.light === 'high'`, 'encendido', 20000);
  await p.wait(550);
}

export async function apagar(p) {
  await p.click('Apagar');
  await apagado(p);
  await p.wait(550);
}

/** Entra como Minecraft: el primer renglón es el nombre. Con `from`, desde donde el
 *  túnel deja a cada amigo: 127.77.0.1 es el primero que se invitó. */
export function jugar(address, name, from) {
  const [host, port] = address.split(':');
  return new Promise((r, j) => {
    const s = net.connect({ port: +port, host, localAddress: from }, () => s.write(name + '\n'));
    s.once('data', () => r(s));
    s.on('error', j);
  });
}

export const puerto = p => p.js(`document.querySelector('.address').innerText`);

/** Una orden para la ventana de ensayo. Aparece ya escrita: a medias la leería vacía. */
export function orden(p, file, what) {
  const path = join(p.dir, file);
  writeFileSync(path + '.nuevo', what);
  renameSync(path + '.nuevo', path);
}

/** Lo que le hace Windows a la ventana: ver `app/examples/rehearsal.rs`. */
export const windows = (p, what) => orden(p, 'ventana.txt', what);

/** Lo mismo, y espera lo que contesta la ventana. */
export async function contesta(p, what) {
  const file = join(p.dir, 'ventana-dijo.txt'), said = () => existsSync(file) && readFileSync(file, 'utf8');
  rmSync(file, { force: true });
  windows(p, what);
  for (let i = 0; i < 80 && !said(); i++) await p.wait(50);
  return said();
}

/** Lo que «baja» el navegador a la carpeta de Descargas. */
export const bajar = (p, file) => orden(p, 'bajar.txt', file);

/** La última página que se habría abierto en el navegador. */
export const navegador = p => { try { return readFileSync(join(p.dir, 'navegador.txt'), 'utf8'); } catch { return ''; } };

/** Lo que se «elige» la próxima vez que se abra la ventana de Windows. */
export const elegir = (p, path) => orden(p, 'elegir.txt', path);

const str = t => { const b = Buffer.from(t), n = Buffer.alloc(2); n.writeUInt16BE(b.length); return Buffer.concat([n, b]); };
const tag = (id, name, body) => Buffer.concat([Buffer.from([id]), str(name), body]);
const end = Buffer.from([0]);

/** Un mundo de Minecraft con el `level.dat` justo. */
export function mundo(saves, folder, { name, version, played }) {
  const long = Buffer.alloc(8);
  long.writeBigInt64BE(BigInt(played));
  const data = Buffer.concat([
    tag(8, 'LevelName', str(name)), tag(4, 'LastPlayed', long),
    tag(10, 'Version', Buffer.concat([tag(8, 'Name', str(version)), end])), end,
  ]);
  const dir = join(saves, folder);
  mkdirSync(join(dir, 'region'), { recursive: true });
  writeFileSync(join(dir, 'level.dat'), gzipSync(Buffer.concat([tag(10, '', Buffer.concat([tag(10, 'Data', data), end]))])));
  writeFileSync(join(dir, 'region', 'r.0.0.mca'), Buffer.alloc(50000, 1));
}
