// Reúne las licencias de las librerías que acaban dentro del programa, para que
// se puedan leer desde la ventana. Lo llama `publicar.mjs` en cada versión.
//
//   node herramientas/licencias.mjs
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const systems = ['x86_64-pc-windows-msvc', 'x86_64-unknown-linux-gnu'].flatMap(s => ['--filter-platform', s]);
const asked = ['metadata', '--format-version', '1', '--locked', ...systems];
const all = JSON.parse(execFileSync('cargo', asked, { cwd: root, maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] }));
const packages = new Map(all.packages.map(p => [p.id, p]));
const nodes = new Map(all.resolve.nodes.map(n => [n.id, n]));

// Lo que solo ayuda a compilar no viaja con el programa.
const travels = dep => dep.dep_kinds.some(k => k.kind === null) && !packages.get(dep.pkg).targets.some(t => t.kind.includes('proc-macro'));
const inside = new Set(), pending = [all.packages.find(p => p.name === 'bonfire').id];
while (pending.length) {
  const id = pending.pop();
  if (inside.has(id)) continue;
  inside.add(id);
  pending.push(...nodes.get(id).deps.filter(travels).map(d => d.pkg));
}

// Con varias licencias a elegir se usa la MIT, que es la más corta.
const files = p => {
  const dir = dirname(p.manifest_path);
  const found = readdirSync(dir, { withFileTypes: true }).filter(f => f.isFile() && /^(licen[cs]e|copying|notice|unlicense)/i.test(f.name)).map(f => f.name);
  const mit = / AND /.test(p.license ?? '') ? [] : found.filter(f => /mit/i.test(f));
  return (mit.length ? mit : found).sort().map(f => readFileSync(join(dir, f), 'utf8').replaceAll('\r\n', '\n').trim());
};
const texts = new Map(), bare = [];
const byName = (a, b) => a.name.localeCompare(b.name, 'en') || a.version.localeCompare(b.version, 'en');
const others = [...inside].map(id => packages.get(id)).filter(p => p.source).sort(byName);
for (const p of others) {
  const own = files(p), name = `${p.name} ${p.version}`;
  if (!own.length) bare.push(`${name} (${p.license}), de ${p.authors.map(a => a.replace(/\s*<.*>/, '')).join(', ') || 'sus autores'}: ${p.repository ?? 'crates.io'}`);
  for (const text of own) {
    const key = text.replace(/\s+/g, ' ');
    if (!texts.has(key)) texts.set(key, { text, names: [] });
    texts.get(key).names.push(name);
  }
}
const parts = [...texts.values()].map(({ text, names }) => `──── ${names.join(', ')} ────\n\n${text}`);
const head = '════ Librerías de Rust ════\n\nCuando una se ofrece con varias licencias a elegir, bonfire usa la MIT.';
const tail = `──── Su paquete no trae el texto. Las que son MIT usan el mismo de la primera lista ────\n\n${bare.join('\n')}`;
// Es de C y solo viaja en el de Linux. El texto de su licencia ya está arriba, con el de otras.
const openssl = '──── OpenSSL, en el programa de Linux ────\n\nCopyright (c) The OpenSSL Project Authors. Licencia Apache 2.0: https://www.openssl.org';
const body = [head, ...parts, tail, openssl].join('\n\n\n') + '\n';
writeFileSync(join(root, 'app/assets/licencias-librerias.txt'), body);
console.log(`${others.length} librerías, ${texts.size} textos, ${Math.round(body.length / 1024)} KB`);
