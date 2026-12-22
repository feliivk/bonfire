// Lo que cuenta la página de una versión en GitHub: su apartado de CHANGELOG.md y qué
// archivo es para quién.
//
//   node herramientas/notas.mjs 0.3.7
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const version = process.argv[2];
const parts = readFileSync(join(import.meta.dirname, '../CHANGELOG.md'), 'utf8').split(/^## /m).slice(1);
const at = parts.findIndex(part => part.split(/\s/, 1)[0] === version);
if (at < 0) {
  console.error(`Falta la ${version} en CHANGELOG.md`);
  process.exit(1);
}
const told = parts[at].split('\n').slice(1).join('\n').trim(), before = parts[at + 1]?.split(/\s/, 1)[0];
const page = 'https://github.com/feliivk/bonfire';
console.log(`${told}

## Downloads

| File | For |
| --- | --- |
| \`bonfire-${version}.msi\` | **Windows.** Installs in one go, without administrator rights, and opens |
| \`bonfire-${version}.exe\` | **Windows, nothing to install.** A single file: put it where you like and double click |
| \`bonfire_${version}_amd64.deb\` | **Ubuntu 22.04, Debian 12 and newer.** An early preview |
| \`bonfire-${version}-linux-x64.tar.gz\` | **Other Linux distributions.** An early preview; needs WebKitGTK 4.1 |

Windows may warn that it does not know the program: **More info**, then **Run anyway**.
\`SHA256SUMS\` has the fingerprint of every file, and \`novedades.json\` is what the update button reads.
${before ? `\n**Every change:** ${page}/compare/v${before}...v${version}` : ''}`);
