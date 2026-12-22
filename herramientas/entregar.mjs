// Manda a GitHub una versión ya preparada: la rama, la etiqueta y, aparte, el programa
// que se compiló y se firmó en este PC. Con eso, .github/workflows/release.yml hace los
// instaladores y publica la versión.
//
//   node herramientas/entregar.mjs
//
// El programa viaja en una rama sin historial, `entrega-X.Y.Z`, que se borra sola al
// terminar. Así basta con el git de siempre, sin más claves ni más programas.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { check } from './firma.mjs';

const root = resolve(import.meta.dirname, '..'), dist = join(root, 'dist');
const run = (args, input) => execFileSync('git', args, { cwd: root, encoding: 'utf8', input, stdio: ['pipe', 'pipe', 'inherit'] }).trim();
const git = (...args) => run(args);
const stop = why => { console.error(why); process.exit(1); };

const { version, file } = check(dist);
const tag = `v${version}`, built = JSON.parse(readFileSync(join(dist, 'entrega.json'), 'utf8'));
if (git('status', '--porcelain')) stop('Hay cambios que no están en ningún commit.');
if (git('tag', '--points-at', 'HEAD', tag) !== tag) stop(`Este commit no lleva la etiqueta ${tag}.`);
if (built.version !== version || built.tree !== git('rev-parse', 'HEAD^{tree}')) stop('Lo que se compiló no es lo que hay en este commit. Vuelve a ejecutar publicar.mjs.');

// Un correo que llega a GitHub ya no se puede quitar del todo.
const mails = [git('config', 'user.email'), ...git('log', '--format=%ae%n%ce', 'origin/main..HEAD').split('\n'), git('for-each-ref', '--format=%(taggeremail:trim)', `refs/tags/${tag}`)];
if (mails.some(mail => mail && !mail.endsWith('@users.noreply.github.com'))) stop('Algún commit lleva un correo de verdad. Pon el privado de GitHub con git config user.email y rehaz esos commits.');

const files = [file, 'novedades.json'].map(name => `100644 blob ${git('hash-object', '-w', join(dist, name))}\t${name}`);
const commit = git('commit-tree', run(['mktree'], files.join('\n') + '\n'), '-m', `chore: deliver ${version}`);
git('push', '--atomic', 'origin', 'main', tag, `+${commit}:refs/heads/entrega-${version}`);
console.log(`Entregada la ${version}. GitHub tarda unos 20 minutos en publicarla.`);
