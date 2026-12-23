// Bringing in a server already owned and turning it on as is.
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, turnOff, pick, turnOn, makeWorld } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

await run({ env: { REHEARSAL_PC: '1' } }, async (p, ok) => {
  await p.resize(1180, 740);
  const own = join(p.dir, 'pc', 'Servers', 'cursed-walking');
  const before = readFileSync(join(own, 'server.properties'), 'utf8');
  await p.click('Create server');
  await p.click('Import');
  await p.text('Cursed walking');
  await p.wait(200);
  await p.shot('42-import');
  await p.click('css:.hit');
  await p.text('A copy is made');
  ok(await p.js(`document.querySelector('#name').value`) === 'Cursed walking', 'suggests its name');
  ok(!(await p.js(`!!document.querySelector('.summary input[type=checkbox]')`)), 'its terms were already accepted');
  await p.shot('43-review', { full: true });
  await p.click('css:.summary .btn-main');
  await isOff(p, 'imported');
  await p.shot('44-imported');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 4`, 'its four mods');
  await p.shot('45-its-mods');
  ok(await p.js(`[...document.querySelectorAll('td.mod-site')].map(e => e.innerText).sort().join()`) === 'CurseForge,Modrinth,Modrinth,Not recognized', 'it is known where each one came from: ' + await p.js(`[...document.querySelectorAll('td.mod-site')].map(e => e.innerText).join()`));
  ok(!(await p.js(`document.querySelector('main').innerText.includes('Recognize them')`)), 'and it does not ask to look them up again');
  await turnOn(p);
  await p.wait(400);
  await p.shot('47-imported-on');
  ok(readFileSync(join(own, 'server.properties'), 'utf8') === before, 'the original did not change');
  await turnOff(p);

  // A zip whose version is not known.
  const odd = join(p.dir, 'odd');
  mkdirSync(odd, { recursive: true });
  writeFileSync(join(odd, 'server.jar'), 'nothing');
  writeFileSync(join(odd, 'start.bat'), 'java -Xmx2G -jar server.jar nogui\r\n');
  writeFileSync(join(odd, 'server.properties'), 'server-ip=127.0.0.1\nserver-port=25599\n');
  await p.click('Create server');
  await p.click('Import');
  pick(p, odd);
  await p.click('Choose a folder');
  await p.text('The version was not found');
  await p.click('css:.summary .btn-main');
  await p.wait(200);
  ok(await p.js(`document.activeElement.id`) === 'version', 'goes to what is missing: ' + await p.js(`document.activeElement.outerHTML.slice(0, 200)`));
  await p.shot('48-no-version', { full: true });

  // The world may be in another folder, or not be there.
  const look = checkWidths(p, ok);
  const review = async (path, button) => {
    await p.click('Create server');
    await p.click('Import');
    if (await p.js(`document.querySelector('main').innerText.includes('Choose another')`)) await p.click('Choose another');
    pick(p, path);
    await p.click(button);
    await p.text('A copy is made');
    await p.wait(200);
    return p.js(`document.querySelector('main').innerText`);
  };
  const far = join(p.dir, 'far');
  mkdirSync(join(far, 'servidor'), { recursive: true });
  writeFileSync(join(far, 'servidor', 'paper-26.3-12.jar'), 'nothing');
  writeFileSync(join(far, 'servidor', 'start.bat'), 'java -Xmx2G -jar paper-26.3-12.jar nogui\r\n');
  const named = name => writeFileSync(join(far, 'servidor', 'server.properties'), `server-ip=127.0.0.1\nlevel-name=${name}\n`);
  makeWorld(join(far, 'worlds'), 'village', { name: 'Village', version: '26.3', played: 1766000000000 });
  named('../worlds/village');
  const away = await review(join(far, 'servidor'), 'Choose a folder');
  ok(away.includes('Its world is in another folder'), 'says where the world is');
  ok(!away.includes('only open it if you trust whoever made it'), 'about what is already on the PC it does not warn');
  await p.shot('49-world-outside', { full: true });
  await look('world-outside', [320]);
  named('../worlds/other');
  const lost = await review(join(far, 'servidor'), 'Choose a folder');
  ok(lost.includes('Its world is missing') && lost.includes('../worlds/other'), 'warns that the world is missing');
  await p.shot('49b-world-lost', { full: true });
  await look('world-lost', [320]);

  // A file is usually someone else's, and a server is a program.
  const zip = join(p.dir, 'from-someone.zip');
  execFileSync(join(process.env.SystemRoot, 'System32', 'tar.exe'), ['-a', '-c', '-f', zip, '-C', join(far, 'servidor'), '.']);
  const foreign = await review(zip, 'Choose a file');
  ok(foreign.includes('only open it if you trust whoever made it'), 'reminds that it is a program');
  await p.shot('49c-from-someone-else', { full: true });
  // Pressing the same thing again does not discard what was chosen.
  await p.click('css:.segments label:has(input:checked)');
  await p.wait(200);
  ok(await p.js(`document.querySelector('main').innerText.includes('A copy is made')`), 'what was chosen stays');

  // A modpack may carry inside it mods from whoever made it.
  const pack = join(p.dir, 'modpack'), index = { formatVersion: 1, game: 'minecraft', versionId: '1', name: 'From someone', files: [], dependencies: { minecraft: '26.3', 'fabric-loader': '0.17.2' } };
  mkdirSync(join(pack, 'overrides', 'mods'), { recursive: true });
  writeFileSync(join(pack, 'modrinth.index.json'), JSON.stringify(index));
  writeFileSync(join(pack, 'overrides', 'mods', 'theirs.jar'), 'nothing');
  const packed = join(p.dir, 'from-someone-pack.zip');
  execFileSync(join(process.env.SystemRoot, 'System32', 'tar.exe'), ['-a', '-c', '-f', packed, '-C', pack, '.']);
  const inside = await review(packed, 'Choose a file');
  ok(inside.includes('It has mods, which are programs'), 'in a modpack too');
  await p.shot('49d-modpack-from-someone-else', { full: true });

  // What another bonfire exported: a made-up drawing and the same mod twice.
  const theirs = join(p.dir, 'from-another-bonfire');
  const mine = JSON.parse(readFileSync(join(p.dir, 'bonfire/servidores/cursed-walking/bonfire.json'), 'utf8'));
  mkdirSync(join(theirs, 'servidor'), { recursive: true });
  writeFileSync(join(theirs, 'servidor', 'server.properties'), 'server-ip=127.0.0.1\n');
  writeFileSync(join(theirs, 'bonfire.json'), JSON.stringify({ ...mine, name: 'From another', icon: { drawing: '../../%FF' }, addons: [...mine.addons, ...mine.addons] }));
  await review(theirs, 'Choose a folder');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.until(`document.querySelector('h1')?.innerText === 'From another'`, 'it gets imported');
  await p.wait(500);
  ok(!p.ended(), 'the window is still there');

  // An image from another page is not requested: it could point anywhere.
  const asked = await p.js(`new Promise(r => {
    document.addEventListener('securitypolicyviolation', e => r(e.effectiveDirective), { once: true });
    new Image().src = 'http://127.0.0.1:9/x.png';
    setTimeout(() => r('it asked for it'), 3000);
  })`);
  ok(asked === 'img-src', 'the browser would not ask for it either: ' + asked);
});
