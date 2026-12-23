// What a version's page on GitHub says: its section of CHANGELOG.md and which file is for whom.
//
// node tools/notes.mjs 0.3.7
import { changes } from './changes.mjs';

const version = process.argv[2], all = changes('CHANGELOG.md');
const at = all.findIndex(one => one.version === version);
if (at < 0) {
  console.error(`There is no ${version} in CHANGELOG.md`);
  process.exit(1);
}
const told = all[at].text, before = all[at + 1]?.version;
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
