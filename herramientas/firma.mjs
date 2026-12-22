// La firma de las versiones: crea la clave, firma un aviso y comprueba que una
// carpeta trae justo lo que se firmó.
//
//   node herramientas/firma.mjs crear
//   node herramientas/firma.mjs comprobar dist
//
// La clave privada vive fuera del repositorio, en el PC de quien publica, y GitHub
// no la ve nunca. Así, quien entrara en esa cuenta no podría hacer pasar por
// bonfire un programa suyo.
import { execFileSync } from 'node:child_process';
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

const HOME = process.env.BONFIRE_FIRMA ?? join(homedir(), 'bonfire-firma'), KEY = join(HOME, 'clave-privada.pem');
const README = `Esta es la clave con la que se firman las versiones de bonfire.

- No la subas a ningún sitio ni se la pases a nadie. Quien la tenga puede hacer un
  programa que bonfire acepte como suyo.
- Guarda una copia de esta carpeta en un USB. Si se pierde, quien ya use bonfire
  tendrá que descargar la siguiente versión a mano.
- No hace falta abrirla: la usa sola herramientas/publicar.mjs.
`;

const code = resolve(import.meta.dirname, '../motor/src/update.rs');
const known = () => readFileSync(code, 'utf8').match(/KEYS: \[&str; \d+\] = \[([^\]]*)\]/)[1].match(/[0-9a-f]{64}/g) ?? [];
const publicHex = key => Buffer.from(createPublicKey(key).export({ format: 'jwk' }).x, 'base64url').toString('hex');
const fromHex = hex => createPublicKey({ key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(hex, 'hex').toString('base64url') }, format: 'jwk' });

/** Todo lo que cuenta el aviso. Son las mismas líneas que arma `Notice::signed` en update.rs. */
const lines = ({ version, file, size, sha256, notes }) => Buffer.from(['bonfire', version, file, size, sha256, ...notes].join('\n'));

export const seal = (notice, key) => ({ ...notice, signature: sign(null, lines(notice), key).toString('hex') });

/** La clave de este PC, si es una de las que acepta el programa. */
export function mine() {
  if (!existsSync(KEY)) throw new Error(`Falta la clave para firmar, que va en ${KEY}`);
  const key = createPrivateKey(readFileSync(KEY));
  if (!known().includes(publicHex(key))) throw new Error('La clave de este PC no es ninguna de las que acepta bonfire (KEYS, en motor/src/update.rs).');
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

function create() {
  // Nunca encima de otra: perderla deja sin actualizaciones a quien ya use bonfire.
  if (existsSync(KEY)) return console.log(`Ya hay una clave. La pública es ${publicHex(createPrivateKey(readFileSync(KEY)))}`);
  mkdirSync(HOME, { recursive: true });
  // Solo la lee esta cuenta, y antes de que haya nada dentro.
  if (process.platform === 'win32') execFileSync('icacls', [HOME, '/inheritance:r', '/grant:r', `${process.env.USERDOMAIN}\\${process.env.USERNAME}:(OI)(CI)F`], { stdio: 'ignore' });
  const { privateKey } = generateKeyPairSync('ed25519');
  writeFileSync(KEY, privateKey.export({ type: 'pkcs8', format: 'pem' }), { mode: 0o600, flag: 'wx' });
  writeFileSync(join(HOME, 'LEEME.txt'), README);
  console.log(`Clave creada en ${HOME}\nLa pública, para KEYS en motor/src/update.rs: ${publicHex(privateKey)}`);
}

if (resolve(process.argv[1]) === import.meta.filename) {
  const [what, folder] = process.argv.slice(2);
  if (what === 'crear') create();
  else if (what === 'comprobar' && folder) {
    const { version, file } = check(folder);
    console.log(`${file} es la ${version} y lleva la firma de bonfire`);
  } else {
    console.error('node herramientas/firma.mjs crear | comprobar <carpeta>');
    process.exitCode = 1;
  }
}
