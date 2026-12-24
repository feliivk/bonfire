// Version signing: creates the key, saves it with a passphrase, signs a notice and checks that a
// folder holds exactly what was signed.
//
//     node tools/sign.mjs create
//     node tools/sign.mjs protect        set a passphrase on it, or change it
//     node tools/sign.mjs check dist
//
// The private key lives outside the repository, on the PC of whoever releases, and GitHub never
// sees it. That way, someone who got into that account could not pass off a program of theirs as
// bonfire.
import { execFileSync } from 'node:child_process';
import { createCipheriv, createDecipheriv, createHash, createPrivateKey, createPublicKey, generateKeyPairSync, randomBytes, scryptSync, sign, verify } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

// Open is how it was saved before there was a passphrase.
const HOME = process.env.BONFIRE_FIRMA ?? join(homedir(), 'bonfire-firma'), OPEN = join(HOME, 'clave-privada.pem'), LOCKED = join(HOME, 'clave-privada.json');
const README = `This is the key that signs the versions of bonfire.

- It is encrypted with the passphrase you chose. Without it the key is useless,
  and nobody can recover it: write it down wherever you keep the others.
- Do not upload it anywhere or give it to anyone. Whoever has the key and the
  passphrase can make a program that bonfire takes for its own.
- Keep a copy of this folder on a USB stick. If it is lost, everyone who already
  uses bonfire will have to download the next version by hand.
- There is no need to open it: tools/release.mjs uses it on its own, and asks for
  the passphrase once it has finished compiling.
`;

const code = resolve(import.meta.dirname, '../engine/src/update.rs');
const known = () => readFileSync(code, 'utf8').match(/KEYS: \[&str; \d+\] = \[([^\]]*)\]/)[1].match(/[0-9a-f]{64}/g) ?? [];
const publicHex = key => Buffer.from(createPublicKey(key).export({ format: 'jwk' }).x, 'base64url').toString('hex');
const fromHex = hex => createPublicKey({ key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(hex, 'hex').toString('base64url') }, format: 'jwk' });

/** Which program it is and one of its lists of changes. They are the same lines `Notice::signed`
 *  builds in update.rs. */
const lines = ({ version, file, size, sha256 }, notes) => {
  // bonfire takes a tab or any other of these for a trick and rejects the notice, signed or not.
  const odd = notes.find(note => /\p{Cc}/u.test(note));
  if (odd) throw new Error(`There is a character that cannot be seen, maybe a tab, in this change: ${JSON.stringify(odd)}`);
  return Buffer.from(['bonfire', version, file, size, sha256, ...notes].join('\n'));
};

/** Each language has its own signature: the versions before 0.3.9 only know the first one. */
export const seal = (notice, key) => {
  const signature = notes => sign(null, lines(notice, notes), key).toString('hex');
  return { ...notice, signature: signature(notice.notes), signature_en: signature(notice.notes_en) };
};

// Trying a passphrase costs 128 MB and half a second: guessing it by brute force is not worth it.
const COST = { N: 2 ** 17, r: 8, p: 1, maxmem: 2 ** 28 }, CIPHER = 'aes-256-gcm';
const stretch = (words, salt) => scryptSync(words.normalize('NFC'), salt, 32, COST);

function lock(key, words) {
  const salt = randomBytes(16), iv = randomBytes(12), cipher = createCipheriv(CIPHER, stretch(words, salt), iv);
  const data = Buffer.concat([cipher.update(key.export({ type: 'pkcs8', format: 'der' })), cipher.final()]);
  // The public one is in plain view: that way it is known which one it is without asking for the
  // passphrase.
  return { public: publicHex(key), ...Object.fromEntries(Object.entries({ salt, iv, tag: cipher.getAuthTag(), data }).map(([name, bytes]) => [name, bytes.toString('hex')])) };
}

/** The key, or nothing if that is not the passphrase. */
function unlock(box, words) {
  const { salt, iv, tag, data } = Object.fromEntries(Object.entries(box).map(([name, hex]) => [name, Buffer.from(hex, 'hex')]));
  const decipher = createDecipheriv(CIPHER, stretch(words, salt), iv, { authTagLength: 16 }).setAuthTag(tag);
  try {
    return createPrivateKey({ key: Buffer.concat([decipher.update(data), decipher.final()]), format: 'der', type: 'pkcs8' });
  } catch {
    return null;
  }
}

/** Asks without what is typed being visible or staying in any history. */
let piped;
function ask(question) {
  const { stdin, stdout } = process;
  if (!stdin.isTTY) {
    // That terminal does not allow hiding it, and it would show on the screen.
    if (process.env.TERM_PROGRAM === 'mintty') throw new Error('What you type would be visible here. Do it from PowerShell.');
    piped ??= readFileSync(0, 'utf8').split(/\r?\n/);
    return Promise.resolve(piped.shift() ?? '');
  }
  return new Promise((done, fail) => {
    let typed = '';
    const end = () => { stdin.off('data', hear).setRawMode(false).pause(); stdout.write('\n'); };
    const hear = chunk => {
      if (chunk.startsWith('\x1b')) return; // arrows and such
      for (const letter of chunk) {
        if (letter === '\r' || letter === '\n') { end(); return done(typed); }
        if (letter === '\x03') { end(); return fail(new Error('Nothing was changed.')); }
        if (letter === '\b' || letter === '\x7f') typed = [...typed].slice(0, -1).join('');
        else if (letter >= ' ') typed += letter;
      }
    };
    stdout.write(question);
    stdin.setRawMode(true).setEncoding('utf8').on('data', hear).resume();
  });
}

async function open() {
  if (!existsSync(LOCKED)) return createPrivateKey(readFileSync(OPEN));
  const box = JSON.parse(readFileSync(LOCKED, 'utf8'));
  for (let left = 3; left--;) {
    const key = unlock(box, await ask('Passphrase of the signing key: '));
    if (key) return key;
    console.error(left ? 'That is not it. Try again.' : 'That is not it either.');
  }
  throw new Error('Without the passphrase nothing can be signed.');
}

/** That there is a key and it is one the program accepts. Does not ask for the passphrase. */
export function ready() {
  if (!existsSync(LOCKED) && !existsSync(OPEN)) throw new Error(`The signing key is missing. It goes in ${HOME}`);
  const mine = existsSync(LOCKED) ? JSON.parse(readFileSync(LOCKED, 'utf8')).public : publicHex(createPrivateKey(readFileSync(OPEN)));
  if (!known().includes(mine)) throw new Error('The key on this PC is none of the ones bonfire accepts (KEYS, in engine/src/update.rs).');
}

/** This PC's key. If it has a passphrase, asks for it. */
export async function mine() {
  ready();
  const key = await open();
  if (!known().includes(publicHex(key))) throw new Error('That key is not the one its file says.');
  return key;
}

/** A folder's notice, if it is signed and the program next to it is the one it describes. */
export function check(folder) {
  const notice = JSON.parse(readFileSync(join(folder, 'novedades.json'), 'utf8'));
  const signed = (notes, signature) => known().some(hex => verify(null, lines(notice, notes ?? []), fromHex(hex), Buffer.from(signature ?? '', 'hex')));
  if (!signed(notice.notes, notice.signature) || !signed(notice.notes_en, notice.signature_en)) throw new Error('The notice does not have bonfire\'s signature.');
  const body = readFileSync(join(folder, notice.file));
  if (body.length !== notice.size || createHash('sha256').update(body).digest('hex') !== notice.sha256) throw new Error('The program is not the one that was signed.');
  return notice;
}

/** Saves it encrypted. The previous one is only removed once the new one could be opened. */
async function keep(key) {
  const words = await ask('Choose a passphrase: ');
  if ([...words].length < 12) throw new Error('It is too short: use at least 12 letters. Four separate words work well.');
  if (await ask('Type it again: ') !== words) throw new Error('They are not the same. Nothing was changed.');
  const fresh = LOCKED + '.new';
  writeFileSync(fresh, JSON.stringify(lock(key, words), null, 2) + '\n', { mode: 0o600 });
  const back = unlock(JSON.parse(readFileSync(fresh, 'utf8')), words);
  if (!back || publicHex(back) !== publicHex(key)) throw new Error('It could not be saved properly. The previous one is still there.');
  renameSync(fresh, LOCKED);
  writeFileSync(join(HOME, 'README.txt'), README);
  if (!existsSync(OPEN)) return;
  writeFileSync(OPEN, Buffer.alloc(statSync(OPEN).size));
  rmSync(OPEN);
}

async function create() {
  // Never on top of another: losing it leaves whoever already uses bonfire without updates.
  if (existsSync(LOCKED) || existsSync(OPEN)) return console.log(`There is already a key in ${HOME}`);
  mkdirSync(HOME, { recursive: true });
  // Only this account can read it, and before there is anything inside.
  if (process.platform === 'win32') execFileSync('icacls', [HOME, '/inheritance:r', '/grant:r', `${process.env.USERDOMAIN}\\${process.env.USERNAME}:(OI)(CI)F`], { stdio: 'ignore' });
  const { privateKey } = generateKeyPairSync('ed25519');
  await keep(privateKey);
  console.log(`Key created in ${HOME}\nThe public one, for KEYS in engine/src/update.rs: ${publicHex(privateKey)}`);
}

async function protect() {
  await keep(await mine());
  console.log('Done: from now on, signing a version asks for the passphrase.\nIf you have another copy of the folder, replace it with this one: the previous one worked without it.');
}

if (resolve(process.argv[1]) === import.meta.filename) {
  const [what, folder] = process.argv.slice(2);
  try {
    if (what === 'create') await create();
    else if (what === 'protect') await protect();
    else if (what === 'check' && folder) {
      const { version, file } = check(folder);
      console.log(`${file} is ${version} and has bonfire's signature`);
    } else throw new Error('node tools/sign.mjs create | protect | check <folder>');
  } catch (e) {
    console.error(e.message);
    process.exitCode = 1;
  }
}
