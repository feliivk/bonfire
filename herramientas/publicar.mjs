// Prepara una versión para repartirla: compila el programa, lo deja en `dist`
// con su número y escribe al lado el aviso que lee el botón de actualizar.
//
//   node herramientas/publicar.mjs
//
// El número sale de Cargo.toml. Lo que cuenta, de su apartado en docs/novedades.md.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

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
const told = read('docs/novedades.md').split(/^## /m).find(part => part.split(/\s/, 1)[0] === version);
const notes = (told?.match(/^- .+$/gm) ?? []).map(line => line.slice(2));
if (!notes.length) {
  console.error(`Falta contar la ${version} en docs/novedades.md`);
  process.exit(1);
}

execFileSync(process.execPath, [join(import.meta.dirname, 'licencias.mjs')], { stdio: 'inherit' });
execFileSync('cargo', ['build', '--release', '-p', 'bonfire'], { cwd: root, stdio: 'inherit' });
const built = join(resolve(process.env.CARGO_TARGET_DIR ?? join(root, 'target')), 'release', 'bonfire.exe');
const dist = join(root, 'dist'), file = `bonfire-${version}.exe`, body = readFileSync(built);
// Lo pone `app/build.rs`. Si dejara de hacerlo no se notaría en nada.
if (searchFlags(body) !== 0x800) {
  console.error('El programa cargaría bibliotecas de la carpeta en la que esté. Mira app/build.rs.');
  process.exit(1);
}
mkdirSync(dist, { recursive: true });
copyFileSync(built, join(dist, file));
// El que se abre. Si ya está, no se toca: se actualiza él solo con su botón.
if (!existsSync(join(dist, 'bonfire.exe'))) copyFileSync(built, join(dist, 'bonfire.exe'));
const sha256 = createHash('sha256').update(body).digest('hex');
writeFileSync(join(dist, 'novedades.json'), JSON.stringify({ version, notes, file, size: body.length, sha256 }, null, 2) + '\n');
console.log(`dist/${file} · ${(body.length / 1e6).toFixed(1)} MB · ${notes.length} novedades`);
