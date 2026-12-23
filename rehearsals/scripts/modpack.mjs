// Setting up modpacks and moving them to another version: the Modrinth ones right here, and the
// CurseForge ones with what the browser downloads or with another launcher's instance.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, turnOff, arrive, turnOn, opened } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

const hits = `[...document.querySelectorAll('button.hit strong')].map(e => e.innerText).join()`;
const dialog = `document.querySelector('.dialog')?.innerText`;
const names = `[...document.querySelectorAll('.mods tbody tr')].map(r => r.querySelector('strong').innerText + (r.dataset.off === undefined ? '' : ' (no)')).join()`;

await run({ env: { REHEARSAL_PC: '1' } }, async (p, ok) => {
  const look = checkWidths(p, ok);
  await p.resize(1180, 740);
  await p.click('Create server');
  await p.click('Modpack');
  await p.click('Modrinth');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'modpacks');
  await p.wait(300);
  await p.shot('50-modpacks');
  await p.click('css:.hit');
  await p.text('What it has');
  await p.until(`document.querySelector('#version')?.value`, 'versions');
  await p.wait(300);
  await p.shot('51-modpack', { full: true });
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await isOff(p, 'set up');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length > 0`, 'its mods');
  await p.wait(300);
  await p.shot('52-modpack-mods');
  ok(!(await p.js(`document.body.innerText.includes('Look for new versions')`)), 'the modpack decides the versions');
  await p.click('css:.mod-open');
  await p.wait(500);
  await p.shot('53-modpack-sheet');
  await p.click('Close');
  await turnOn(p);
  await turnOff(p);
  await p.click('Settings');
  await p.click('General');
  await p.text('To change to another version');
  await p.wait(300);
  await p.shot('54-modpack-settings');

  // When its author releases another version, it is moved to it and it is possible to go back.
  await p.click('Mods');
  await p.click('Change version');
  await p.until(`document.querySelector('#modpack-version')?.value`, 'the published ones');
  ok(await p.js(`document.querySelector('.dialog .btn-main').disabled`), 'the one it already has cannot be chosen');
  await p.key('Escape', 'Escape', 27);
  writeFileSync(join(p.dir, 'bluemap'), '');
  await p.wait(200);
  await p.click('Change version');
  await p.until(`document.querySelectorAll('#modpack-version option').length === 2`, 'two versions');
  await p.wait(300);
  await p.shot('52a-another-version');
  await look('another-version', [320]);
  // It can be left for another day, with the button or with Escape, and opened again.
  for (const leave of [() => p.click('css:.dialog .row-end .btn-quiet'), () => p.key('Escape', 'Escape', 27)]) {
    await p.click('Choose');
    await p.text('Change to 3.2?');
    await leave();
    await p.until(`!document.querySelector('.dialog')`, 'closed');
    await p.click('Change version');
    await p.until(`document.querySelectorAll('#modpack-version option').length === 2`, 'two versions');
  }
  await p.click('Choose');
  await p.text('Change to 3.2?');
  await p.wait(300);
  await p.shot('52b-change-to-another');
  await p.click('css:.dialog .row-end .btn-main');
  await p.text('It now has 3.2');
  await p.js(`document.querySelectorAll('.dialog details').forEach(d => d.open = true)`);
  await p.wait(300);
  await p.shot('52c-what-changed');
  ok((await p.js(dialog)).includes('1 updated, 1 new and 1 fewer'), 'tells what changed: ' + await p.js(dialog));
  await p.click('Got it');
  await p.text('It had 3.1 before');
  await p.wait(300);
  await p.shot('52d-can-go-back');
  ok(await p.js(names) === 'Just Enough Items (JEI),Lithium', 'the mods of the new one: ' + await p.js(names));
  await turnOn(p);
  await turnOff(p);
  // The backup from before the change brings the world, but not the mods from then.
  await p.click('Backups');
  ok(await p.js(`document.querySelectorAll('.list .item').length`) === 1, 'the world is not saved twice');
  await p.click('Go back to this one');
  await p.text('when the modpack was on 3.1');
  await p.text('use “Go back” in Mods');
  await p.wait(300);
  await p.shot('52f-backup-from-another-version');
  await look('backup-from-another-version', [320]);
  await p.click('Cancel');
  await p.click('Mods');
  await p.click('Go back');
  await p.text('Go back to 3.1?');
  await p.wait(300);
  await p.shot('52e-go-back');
  await p.click('css:.dialog .btn-main');
  await p.until(`${names} === 'Create,Lithium'`, 'the ones from before');
  ok(!(await p.js(`document.body.innerText.includes('before. You can go back')`)), 'there is only one going back');

  // CurseForge is searched with the browser.
  await p.click('Create server');
  await p.click('Modpack');
  await p.text('Instances from other launchers');
  await p.text('There are none yet.');
  await p.wait(300);
  await p.shot('55-curseforge');
  await p.type('css:#search', 'cursed walking');
  await p.choose('[aria-label=Sort]', 'downloads');
  await p.key('Enter', 'Enter', 13);
  await p.wait(200);
  ok(/^https:\/\/www\.curseforge\.com\/minecraft\/search\?.*sortBy=total\+downloads.*search=cursed(%20|\+)walking/.test(opened(p)), 'opens the search: ' + opened(p));

  // What arrives in Downloads shows up by itself; the one for playing says what is missing.
  arrive(p, 'modpack.zip');
  await p.text('Your browser is downloading something');
  await p.text('Its “Server Pack” is missing');
  arrive(p, 'server-pack.zip');
  await p.until(`${hits}.split(',').length === 2`, 'the server pack');
  await p.wait(300);
  await p.shot('56-in-downloads', { full: true });
  await p.click('css:button.hit');
  await p.text('A copy is made');
  await p.wait(300);
  await p.shot('57-official-package', { full: true });
  ok(await p.js(`document.querySelector('.summary h2').innerText`) === 'Forge 1.20.1', 'it is known what it has');
  await p.type('css:#name', 'With the pack');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await isOff(p, 'set up with the official pack');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 2`, 'its two mods');

  // With the instance already used to play, and one of its worlds.
  await p.click('Create server');
  await p.click('Modpack');
  await p.text('Instances from other launchers');
  const own = `[...document.querySelectorAll('button.hit')].at(-1)`;
  await p.until(`${own}.innerText.includes('4 mods')`, 'the instance');
  await p.js(`${own}.click()`);
  await p.text('arrive turned off');
  await p.click('Go on with “The shelter”');
  await p.wait(300);
  await p.shot('58-instance', { full: true });
  ok((await p.js(`document.querySelector('.facts').innerText.replace(/\\s+/g, ' ')`)).includes('World The shelter'), 'its world goes on');
  await p.type('css:#name', 'With the instance');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await isOff(p, 'set up with the instance');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 5`, 'its five mods');
  await p.wait(300);
  await p.shot('59-instance-mods');
  ok(await p.js(names) === 'Create,Dynamic Lights (no),Just Enough Items (JEI),Sodium (no),Turned off by the user (no)', 'the ones for playing are off: ' + await p.js(names));
  ok(await p.js(`document.querySelectorAll('.mods tbody tr')[1].innerText.includes('only for playing')`), 'and says why');
  await p.click('Just Enough Items (JEI)');
  await p.wait(400);
  await p.shot('59b-curseforge-sheet');
  ok((await p.js(`document.querySelector('.dialog .prose').innerText`)).startsWith('Shows all'), 'tells what it does');
  ok(await p.js(`document.querySelector('.dialog a').href`) === 'https://www.curseforge.com/projects/101', 'goes to its page');
  await p.click('Close');
  await turnOn(p);
  await turnOff(p);

  // Another version comes out: its pack is downloaded and the server moves to it. Then the instance
  // used to play falls behind, and it is said.
  await p.click('Change version');
  await p.text('The current one');
  arrive(p, 'Cursed Walking v3.4 Server Pack.zip');
  await p.until(`[...document.querySelectorAll('.dialog .hit strong')].some(e => e.innerText === 'v3.4')`, 'the new one');
  await p.wait(300);
  await p.shot('59c-from-downloads');
  await look('from-downloads', [320]);
  await p.click('v3.4');
  await p.text('Change to v3.4?');
  await look('change-to-another', [320]);
  await p.click('css:.dialog .row-end .btn-main');
  await p.text('It now has v3.4');
  await p.wait(300);
  await p.shot('59d-what-changes');
  await p.click('Got it');
  await p.text('You play with another version');
  await p.wait(300);
  await p.shot('59e-another-version', { full: true });
  await look('with-modpack', [320, 768]);

  // Whoever prefers to look after the mods one by one leaves the modpack.
  await p.click('Settings');
  await p.click('General');
  await p.click('Stop following it');
  await p.text('Stop following the modpack?');
  await p.wait(300);
  await p.shot('59f-leave-the-modpack');
  await p.click('css:.dialog .btn-main');
  await p.text('It uses Forge 1.20.1');
  await p.click('Mods');
  await p.text('Look for new versions');
  ok(!(await p.js(`document.body.innerText.includes('Change version')`)), 'it no longer follows any');
});
