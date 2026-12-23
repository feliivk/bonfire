// Compila y corre los guiones a la vez, cada uno con su ventana, su carpeta y
// sus servidores inventados. Ninguno toca los servidores del usuario ni abre
// puertos a la red.
//
//   node rehearsals/run.mjs                  todos, salvo los de APART
//   node rehearsals/run.mjs mods ajustes     solo esos
//
// Con `A_LA_VEZ=4` se nota menos en un PC que se está usando.
import { execFileSync, spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { out, root } from './remote.mjs';

const scripts = join(import.meta.dirname, 'scripts');
/** Solo corren si se piden por su nombre: dos salen a internet y el otro pulsa al
 *  azar, así que no es igual dos veces. */
const APART = ['code', 'compatible', 'random'];
const AT_ONCE = Number(process.env.A_LA_VEZ ?? 8);

const all = readdirSync(scripts).map(f => f.replace('.mjs', ''));
const asked = process.argv.slice(2);
const names = asked.length ? asked : all.filter(n => !APART.includes(n));
const unknown = names.filter(n => !all.includes(n));
if (unknown.length) {
  console.log(`No hay guion ${unknown.join(' ni ')}. Hay: ${all.join(', ')}`);
  process.exit(1);
}

try {
  for (const [pack, example] of [['engine', 'fake'], ['bonfire', 'rehearsal']])
    execFileSync('cargo', ['build', '-q', '-p', pack, '--example', example], { cwd: root, stdio: 'inherit' });
} catch {
  process.exit(1);
}

const play = (name, i) => new Promise(done => {
  const env = { ...process.env, PUERTO: String(9341 + i), ENSAYO_PUERTOS: String(30000 + 50 * i) };
  const it = spawn(process.execPath, [join(scripts, name + '.mjs')], { cwd: root, env });
  let text = '';
  for (const pipe of [it.stdout, it.stderr]) pipe.on('data', d => text += d);
  it.on('exit', code => {
    console.log(`── ${name}\n${text.trim()}`);
    done(code === 0);
  });
});

const left = names.map((name, i) => [name, i]), bad = [];
await Promise.all(Array.from({ length: AT_ONCE }, async () => {
  for (let next; (next = left.shift());) if (!(await play(...next))) bad.push(next[0]);
}));
console.log(bad.length ? `\nFallan: ${bad.join(', ')}` : `\nTodo bien: ${names.length} guiones`);
console.log(`Capturas en ${join(out, 'shots')}`);
process.exitCode = bad.length ? 1 : 0;
