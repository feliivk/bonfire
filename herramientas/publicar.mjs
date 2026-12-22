// Prepara una versión para repartirla: compila el programa, lo deja en `dist`
// con su número y escribe al lado, firmado, el aviso que lee el botón de actualizar.
//
//   node herramientas/publicar.mjs
//
// El número sale de Cargo.toml. Lo que cuenta la ventana, de docs/novedades.md, y lo
// que cuenta GitHub, de CHANGELOG.md. Para mandarla está entregar.mjs.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { mine, seal } from './firma.mjs';

/** Dónde busca Windows las bibliotecas que carga al abrir este programa. */
function searchFlags(exe) {
  const head = exe.readUInt32LE(0x3c), optional = head + 24, sections = optional + exe.readUInt16LE(head + 20);
  const rva = exe.readUInt32LE(optional + 112 + 8 * 10);
  for (let at = sections; at < sections + 40 * exe.readUInt16LE(head + 6); at += 40) {
    const start = exe.readUInt32LE(at + 12), from = exe.readUInt32LE(at + 20);
    if (rva >= start && rva < start + exe.readUInt32LE(at + 16)) return exe.readUInt16LE(rva - start + from + 0x4e);
  }
  return 0;
}

const root = resolve(import.meta.dirname, '..');
const read = file => readFileSync(join(root, file), 'utf8');
const version = read('Cargo.toml').match(/\[workspace\.package\]\s+version = "([^"]+)"/)[1];
const told = file => {
  const part = read(file).split(/^## /m).find(part => part.split(/\s/, 1)[0] === version);
  const lines = (part?.match(/^- .+$/gm) ?? []).map(line => line.slice(2));
  if (lines.length) return lines;
  console.error(`Falta contar la ${version} en ${file}`);
  process.exit(1);
};
const notes = told('docs/novedades.md');
told('CHANGELOG.md');
// Antes de compilar, por si falta.
const key = mine();

execFileSync(process.execPath, [join(import.meta.dirname, 'licencias.mjs')], { stdio: 'inherit' });
// Lo que se va a compilar, tal como quedaría en un commit. `entregar.mjs` mira después
// que la etiqueta tenga justo eso.
const index = join(tmpdir(), `bonfire-${process.pid}.index`);
copyFileSync(join(root, '.git', 'index'), index);
const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8', env: { ...process.env, GIT_INDEX_FILE: index } }).trim();
git('add', '-A');
const tree = git('write-tree');
rmSync(index);
// El compilador apunta en el programa de qué archivo sale cada error, con su ruta entera:
// llevaría el nombre de usuario de quien lo hizo.
const hide = `target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=${homedir()}=~']`;
execFileSync('cargo', ['build', '--release', '--locked', '-p', 'bonfire', '--config', hide], { cwd: root, stdio: 'inherit' });
const built = join(resolve(process.env.CARGO_TARGET_DIR ?? join(root, 'target')), 'release', 'bonfire.exe');
const dist = join(root, 'dist'), file = `bonfire-${version}.exe`, body = readFileSync(built);
// Lo pone `app/build.rs`. Si dejara de hacerlo no se notaría en nada.
if (searchFlags(body) !== 0x800) {
  console.error('El programa cargaría bibliotecas de la carpeta en la que esté. Mira app/build.rs.');
  process.exit(1);
}
if ([homedir(), homedir().replaceAll('\\', '/')].some(path => body.includes(path) || body.includes(Buffer.from(path, 'utf16le')))) {
  console.error(`El programa lleva dentro la ruta ${homedir()}.`);
  process.exit(1);
}
mkdirSync(dist, { recursive: true });
copyFileSync(built, join(dist, file));
// El que se abre. Si ya está, no se toca: se actualiza él solo con su botón.
if (!existsSync(join(dist, 'bonfire.exe'))) copyFileSync(built, join(dist, 'bonfire.exe'));
const sha256 = createHash('sha256').update(body).digest('hex');
const notice = seal({ version, notes, file, size: body.length, sha256 }, key);
writeFileSync(join(dist, 'novedades.json'), JSON.stringify(notice, null, 2) + '\n');
writeFileSync(join(dist, 'entrega.json'), JSON.stringify({ version, tree }) + '\n');
console.log(`dist/${file} · ${(body.length / 1e6).toFixed(1)} MB · ${notes.length} novedades · firmado`);
