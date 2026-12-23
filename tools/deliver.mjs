// Sends to GitHub a version already prepared: the branch, the tag and, separately, the program that
// was compiled and signed on this PC. With that, .github/workflows/release.yml makes the installers
// and publishes the version.
//
// node tools/deliver.mjs
//
// The program travels in a branch without history, `delivery-X.Y.Z`, which deletes itself at the
// end. That way the usual git is enough, with no more keys or programs.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { check } from './sign.mjs';

const root = resolve(import.meta.dirname, '..'), dist = join(root, 'dist');
const run = (args, input) => execFileSync('git', args, { cwd: root, encoding: 'utf8', input, stdio: ['pipe', 'pipe', 'inherit'] }).trim();
const git = (...args) => run(args);
const stop = why => { console.error(why); process.exit(1); };

const { version, file } = check(dist);
const tag = `v${version}`, built = JSON.parse(readFileSync(join(dist, 'delivery.json'), 'utf8'));
if (git('status', '--porcelain')) stop('There are changes that are not in any commit.');
if (git('tag', '--points-at', 'HEAD', tag) !== tag) stop(`This commit does not have the tag ${tag}.`);
if (built.version !== version || built.tree !== git('rev-parse', 'HEAD^{tree}')) stop('What was compiled is not what this commit has. Run release.mjs again.');

// An email that reaches GitHub can no longer be fully removed.
const mails = [git('config', 'user.email'), ...git('log', '--format=%ae%n%ce', 'origin/main..HEAD').split('\n'), git('for-each-ref', '--format=%(taggeremail:trim)', `refs/tags/${tag}`)];
if (mails.some(mail => mail && !mail.endsWith('@users.noreply.github.com'))) stop('Some commit has a real email. Set GitHub\'s private one with git config user.email and redo those commits.');

const files = [file, 'novedades.json'].map(name => `100644 blob ${git('hash-object', '-w', join(dist, name))}\t${name}`);
const commit = git('commit-tree', run(['mktree'], files.join('\n') + '\n'), '-m', `chore: deliver ${version}`);
git('push', '--atomic', 'origin', 'main', tag, `+${commit}:refs/heads/delivery-${version}`);
console.log(`Delivered ${version}. GitHub takes about 20 minutes to publish it.`);
