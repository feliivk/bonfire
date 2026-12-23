// Compiles and runs the scripts at the same time, each with its own window, folder and made-up
// servers. None touches the user's servers or opens ports to the network.
//
//     node rehearsals/run.mjs                   all, except the APART ones
//     node rehearsals/run.mjs mods settings     only those
//
// With `AT_ONCE=4` it is less noticeable on a PC that is in use.
import { execFileSync, spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { out, root } from './remote.mjs';

const scripts = join(import.meta.dirname, 'scripts');
/** They only run if asked for by name: two go out to the internet and the other clicks at random,
 *  so it is not the same twice. */
const APART = ['code', 'compatible', 'random'];
const AT_ONCE = Number(process.env.AT_ONCE ?? 8);

const all = readdirSync(scripts).map(f => f.replace('.mjs', ''));
const asked = process.argv.slice(2);
const names = asked.length ? asked : all.filter(n => !APART.includes(n));
const unknown = names.filter(n => !all.includes(n));
if (unknown.length) {
  console.log(`There is no script ${unknown.join(' or ')}. There are: ${all.join(', ')}`);
  process.exit(1);
}

try {
  for (const [pack, example] of [['engine', 'fake'], ['bonfire', 'rehearsal']])
    execFileSync('cargo', ['build', '-q', '-p', pack, '--example', example], { cwd: root, stdio: 'inherit' });
} catch {
  process.exit(1);
}

const play = (name, i) => new Promise(done => {
  const env = { ...process.env, PORT: String(9341 + i), REHEARSAL_PORTS: String(30000 + 50 * i) };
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
console.log(bad.length ? `\nFailed: ${bad.join(', ')}` : `\nAll good: ${names.length} scripts`);
console.log(`Screenshots in ${join(out, 'shots')}`);
process.exitCode = bad.length ? 1 : 0;
