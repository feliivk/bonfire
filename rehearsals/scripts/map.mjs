// Starting a server with a map downloaded from the browser.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, arrive, turnOn, opened } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('Create server');
  await p.text('Download of Minecraft');
  await p.shot('97-new-world', { full: true });
  await p.click('Use a downloaded map');
  await p.text('There are none in Downloads');
  await p.click('Search for maps on CurseForge');
  ok(opened(p).includes('class=worlds'), 'opens the maps section');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.text('Choose which map you want to use');
  arrive(p, 'The tower v2.zip');
  await p.text('Your browser is downloading something');
  await p.text('The tower');
  await p.shot('97-map', { full: true });
  await p.click('css:.capped .option');
  await p.text('It\'s from 1.20.1');
  await p.shot('97-map-chosen', { full: true });
  await p.click('css:.summary .btn-main');
  await isOff(p, 'installed');
  ok(await p.js(`document.querySelector('.camp-name h1').textContent`) === 'The tower', 'it is called like the map');
  const files = join(p.dir, 'bonfire', 'servidores', 'the-tower', 'servidor');
  ok(existsSync(join(files, 'world', 'datapacks', 'rules.zip')), 'the map arrives complete');
  await turnOn(p);
  const lines = readFileSync(join(files, 'server.properties'), 'utf8');
  ok(/gamemode=adventure/.test(lines) && /enable-command-block=true/.test(lines), 'it is played as whoever made it left it');
});
