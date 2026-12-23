// La firma de las versiones: crea la clave, la guarda con contraseña, firma un aviso y
// comprueba que una carpeta trae justo lo que se firmó.
//
//   node herramientas/firma.mjs crear
//   node herramientas/firma.mjs proteger          ponerle contraseña, o cambiársela
//   node herramientas/firma.mjs comprobar dist
//
// La clave privada vive fuera del repositorio, en el PC de quien publica, y GitHub
// no la ve nunca. Así, quien entrara en esa cuenta no podría hacer pasar por
// bonfire un programa suyo.
import { execFileSync } from 'node:child_process';
import { createCipheriv, createDecipheriv, createHash, createPrivateKey, createPublicKey, generateKeyPairSync, randomBytes, scryptSync, sign, verify } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

// Abierta es como se guardaba antes de que hubiera contraseña.
const HOME = process.env.BONFIRE_FIRMA ?? join(homedir(), 'bonfire-firma'), OPEN = join(HOME, 'clave-privada.pem'), LOCKED = join(HOME, 'clave-privada.json');
const README = `Esta es la clave con la que se firman las versiones de bonfire.

- Está cifrada con la contraseña que elegiste. Sin ella no sirve, y nadie puede
  recuperarla: apúntala donde guardes las demás.
- No la subas a ningún sitio ni se la pases a nadie. Quien tenga la clave y la
  contraseña puede hacer un programa que bonfire acepte como suyo.
- Guarda una copia de esta carpeta en un USB. Si se pierde, quien ya use bonfire
  tendrá que descargar la siguiente versión a mano.
- No hace falta abrirla: la usa sola herramientas/publicar.mjs, que pide la
  contraseña al terminar de compilar.
`;

const code = resolve(import.meta.dirname, '../motor/src/update.rs');
const known = () => readFileSync(code, 'utf8').match(/KEYS: \[&str; \d+\] = \[([^\]]*)\]/)[1].match(/[0-9a-f]{64}/g) ?? [];
const publicHex = key => Buffer.from(createPublicKey(key).export({ format: 'jwk' }).x, 'base64url').toString('hex');
const fromHex = hex => createPublicKey({ key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(hex, 'hex').toString('base64url') }, format: 'jwk' });

/** Todo lo que cuenta el aviso. Son las mismas líneas que arma `Notice::signed` en update.rs. */
const lines = ({ version, file, size, sha256, notes }) => Buffer.from(['bonfire', version, file, size, sha256, ...notes].join('\n'));

export const seal = (notice, key) => ({ ...notice, signature: sign(null, lines(notice), key).toString('hex') });

// Probar una contraseña cuesta 128 MB y medio segundo: adivinarla a la fuerza no compensa.
const COST = { N: 2 ** 17, r: 8, p: 1, maxmem: 2 ** 28 }, CIPHER = 'aes-256-gcm';
const stretch = (words, salt) => scryptSync(words.normalize('NFC'), salt, 32, COST);

function lock(key, words) {
  const salt = randomBytes(16), iv = randomBytes(12), cipher = createCipheriv(CIPHER, stretch(words, salt), iv);
  const data = Buffer.concat([cipher.update(key.export({ type: 'pkcs8', format: 'der' })), cipher.final()]);
  // La pública va a la vista: así se sabe cuál es sin pedir la contraseña.
  return { public: publicHex(key), ...Object.fromEntries(Object.entries({ salt, iv, tag: cipher.getAuthTag(), data }).map(([name, bytes]) => [name, bytes.toString('hex')])) };
}

/** La clave, o nada si esa no es la contraseña. */
function unlock(box, words) {
  const { salt, iv, tag, data } = Object.fromEntries(Object.entries(box).map(([name, hex]) => [name, Buffer.from(hex, 'hex')]));
  const decipher = createDecipheriv(CIPHER, stretch(words, salt), iv, { authTagLength: 16 }).setAuthTag(tag);
  try {
    return createPrivateKey({ key: Buffer.concat([decipher.update(data), decipher.final()]), format: 'der', type: 'pkcs8' });
  } catch {
    return null;
  }
}

/** Pregunta sin que se vea lo que se escribe ni quede en ningún historial. */
let piped;
function ask(question) {
  const { stdin, stdout } = process;
  if (!stdin.isTTY) {
    // Esa terminal no deja esconderlo, y saldría en la pantalla.
    if (process.env.TERM_PROGRAM === 'mintty') throw new Error('Aquí se vería lo que escribes. Hazlo desde PowerShell.');
    piped ??= readFileSync(0, 'utf8').split(/\r?\n/);
    return Promise.resolve(piped.shift() ?? '');
  }
  return new Promise((done, fail) => {
    let typed = '';
    const end = () => { stdin.off('data', hear).setRawMode(false).pause(); stdout.write('\n'); };
    const hear = chunk => {
      if (chunk.startsWith('\x1b')) return; // flechas y demás
      for (const letter of chunk) {
        if (letter === '\r' || letter === '\n') { end(); return done(typed); }
        if (letter === '\x03') { end(); return fail(new Error('No se cambió nada.')); }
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
    const key = unlock(box, await ask('Contraseña de la clave de firmar: '));
    if (key) return key;
    console.error(left ? 'No es esa. Prueba otra vez.' : 'Tampoco es esa.');
  }
  throw new Error('Sin la contraseña no se puede firmar.');
}

/** Que haya una clave y sea de las que acepta el programa. No pide la contraseña. */
export function ready() {
  if (!existsSync(LOCKED) && !existsSync(OPEN)) throw new Error(`Falta la clave para firmar, que va en ${HOME}`);
  const mine = existsSync(LOCKED) ? JSON.parse(readFileSync(LOCKED, 'utf8')).public : publicHex(createPrivateKey(readFileSync(OPEN)));
  if (!known().includes(mine)) throw new Error('La clave de este PC no es ninguna de las que acepta bonfire (KEYS, en motor/src/update.rs).');
}

/** La clave de este PC. Si tiene contraseña, la pide. */
export async function mine() {
  ready();
  const key = await open();
  if (!known().includes(publicHex(key))) throw new Error('Esa clave no es la que dice su archivo.');
  return key;
}

/** El aviso de una carpeta, si está firmado y el programa de al lado es el que cuenta. */
export function check(folder) {
  const notice = JSON.parse(readFileSync(join(folder, 'novedades.json'), 'utf8'));
  const by = hex => verify(null, lines(notice), fromHex(hex), Buffer.from(notice.signature ?? '', 'hex'));
  if (!known().some(by)) throw new Error('El aviso no lleva la firma de bonfire.');
  const body = readFileSync(join(folder, notice.file));
  if (body.length !== notice.size || createHash('sha256').update(body).digest('hex') !== notice.sha256) throw new Error('El programa no es el que se firmó.');
  return notice;
}

/** La guarda cifrada. La de antes solo se quita cuando la nueva ya se pudo abrir. */
async function keep(key) {
  const words = await ask('Elige una contraseña: ');
  if ([...words].length < 12) throw new Error('Es muy corta: que tenga al menos 12 letras. Cuatro palabras sueltas van bien.');
  if (await ask('Escríbela otra vez: ') !== words) throw new Error('No son iguales. No se cambió nada.');
  const fresh = LOCKED + '.nuevo';
  writeFileSync(fresh, JSON.stringify(lock(key, words), null, 2) + '\n', { mode: 0o600 });
  const back = unlock(JSON.parse(readFileSync(fresh, 'utf8')), words);
  if (!back || publicHex(back) !== publicHex(key)) throw new Error('No se pudo guardar bien. La de antes sigue igual.');
  renameSync(fresh, LOCKED);
  writeFileSync(join(HOME, 'LEEME.txt'), README);
  if (!existsSync(OPEN)) return;
  writeFileSync(OPEN, Buffer.alloc(statSync(OPEN).size));
  rmSync(OPEN);
}

async function create() {
  // Nunca encima de otra: perderla deja sin actualizaciones a quien ya use bonfire.
  if (existsSync(LOCKED) || existsSync(OPEN)) return console.log(`Ya hay una clave en ${HOME}`);
  mkdirSync(HOME, { recursive: true });
  // Solo la lee esta cuenta, y antes de que haya nada dentro.
  if (process.platform === 'win32') execFileSync('icacls', [HOME, '/inheritance:r', '/grant:r', `${process.env.USERDOMAIN}\\${process.env.USERNAME}:(OI)(CI)F`], { stdio: 'ignore' });
  const { privateKey } = generateKeyPairSync('ed25519');
  await keep(privateKey);
  console.log(`Clave creada en ${HOME}\nLa pública, para KEYS en motor/src/update.rs: ${publicHex(privateKey)}`);
}

async function protect() {
  await keep(await mine());
  console.log('Listo: desde ahora, firmar una versión pide la contraseña.\nSi tienes otra copia de la carpeta, cámbiala por esta: la de antes se podía usar sin ella.');
}

if (resolve(process.argv[1]) === import.meta.filename) {
  const [what, folder] = process.argv.slice(2);
  try {
    if (what === 'crear') await create();
    else if (what === 'proteger') await protect();
    else if (what === 'comprobar' && folder) {
      const { version, file } = check(folder);
      console.log(`${file} es la ${version} y lleva la firma de bonfire`);
    } else throw new Error('node herramientas/firma.mjs crear | proteger | comprobar <carpeta>');
  } catch (e) {
    console.error(e.message);
    process.exitCode = 1;
  }
}
