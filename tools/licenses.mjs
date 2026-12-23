// Gathers the licenses of the libraries that end up inside the program, so they can be read from
// the window. `release.mjs` calls it on each version.
//
// node tools/licenses.mjs
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const systems = ['x86_64-pc-windows-msvc', 'x86_64-unknown-linux-gnu'].flatMap(s => ['--filter-platform', s]);
const asked = ['metadata', '--format-version', '1', '--locked', ...systems];
const all = JSON.parse(execFileSync('cargo', asked, { cwd: root, maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] }));
const packages = new Map(all.packages.map(p => [p.id, p]));
const nodes = new Map(all.resolve.nodes.map(n => [n.id, n]));

// What only helps to compile does not travel with the program.
const travels = dep => dep.dep_kinds.some(k => k.kind === null) && !packages.get(dep.pkg).targets.some(t => t.kind.includes('proc-macro'));
const inside = new Set(), pending = [all.packages.find(p => p.name === 'bonfire').id];
while (pending.length) {
  const id = pending.pop();
  if (inside.has(id)) continue;
  inside.add(id);
  pending.push(...nodes.get(id).deps.filter(travels).map(d => d.pkg));
}

// With several licenses to choose from, MIT is used, which is the shortest.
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
  if (!own.length) bare.push(`${name} (${p.license}), by ${p.authors.map(a => a.replace(/\s*<.*>/, '')).join(', ') || 'its authors'}: ${p.repository ?? 'crates.io'}`);
  for (const text of own) {
    const key = text.replace(/\s+/g, ' ');
    if (!texts.has(key)) texts.set(key, { text, names: [] });
    texts.get(key).names.push(name);
  }
}
const parts = [...texts.values()].map(({ text, names }) => `──── ${names.join(', ')} ────\n\n${text}`);
const head = '════ Rust libraries ════\n\nWhen one is offered with several licenses to choose from, bonfire uses MIT.';
const tail = `──── Their package does not include the text. The ones under MIT use the one of the first list ────\n\n${bare.join('\n')}`;
// It is written in C and only travels in the Linux one. The text of its license is already above,
// with that of others.
const openssl = '──── OpenSSL, in the Linux program ────\n\nCopyright (c) The OpenSSL Project Authors. Apache License 2.0: https://www.openssl.org';
const body = [head, ...parts, tail, openssl].join('\n\n\n') + '\n';
writeFileSync(join(root, 'app/assets/library-licenses.txt'), body);
console.log(`${others.length} libraries, ${texts.size} texts, ${Math.round(body.length / 1024)} KB`);
