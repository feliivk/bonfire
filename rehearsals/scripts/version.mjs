// Moving a server to another version, with its plugins, without losing anything.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, turnOff, make, turnOn } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'It updates', { flame: 'sol', version: '26.2.1' });
  await p.wait(550);
  await turnOn(p);
  await turnOff(p);
  await p.click('Plugins');
  for (const [i, name] of ['Chunky', 'BlueMap'].entries()) {
    if (i) await p.click('Add');
    await p.type('css:#search', name);
    await p.until(`document.querySelectorAll('.hit').length === 1 && document.querySelector('.hit').innerText.includes('${name}')`, name);
    await p.click('css:.hit');
    await p.until(`!document.querySelector('.dialog .btn-main').disabled`, 'it can be added');
    await p.click('css:.dialog .btn-main');
    await p.until(`!document.querySelector('.dialog')`, name + ' added');
  }
  const version = `document.querySelector('.settings select[aria-label="New version"]')`;
  const go = async name => { await p.click('Settings'); await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`); await p.wait(150); };
  await go('General');
  await p.text('There is a newer one.');
  ok(await p.js(version + '.value') === '26.3', 'suggests the newest stable one');
  await p.shot('100-update', { full: true });
  await p.click('Update');
  await p.text('Change to 26.3?');
  await p.wait(300);
  await p.shot('100b-change-to-another');
  await checkWidths(p, ok)('change-to-another', [320]);
  await p.click('css:.dialog .btn-main');
  await p.text('It uses Paper 26.3');
  await isOff(p, 'updated');
  ok(await p.js(`document.querySelectorAll('.toast').length`) === 0, 'no warnings if everything has a version');
  await p.wait(550);
  ok(await p.js(version + '.value') === '', 'the testing ones have to be chosen');
  await p.choose('.settings select[aria-label="New version"]', '26.4.1');
  await p.click('Update');
  await p.text('It\'s for testing and may fail.');
  await p.click('css:.dialog .btn-main');
  await p.text('BlueMap is off');
  await p.shot('101-no-version');
  console.log('notice:', await p.js(`document.querySelector('.toast').innerText`));
  await p.js(`document.querySelector('.toast .btn').click()`);

  await p.click('Plugins');
  const all = `[...document.querySelectorAll('.mods .switch')].map(s => s.getAttribute('aria-label') + ': ' + s.checked).sort().join(', ')`;
  const used = () => p.js(all);
  await p.text('Off: not found for 26.4.1');
  await p.wait(200);
  await p.shot('102-plugin-off');
  ok(await used() === 'Use BlueMap: false, Use Chunky: true', 'only the one without a version stays off: ' + await used());
  await p.click('Look for new versions');
  await p.text('There is nothing new for now.');
  writeFileSync(join(p.dir, 'bluemap'), '');
  await p.wait(550);
  await p.click('Look for new versions');
  await p.text('BlueMap was updated.');
  await p.until(`${all} === 'Use BlueMap: true, Use Chunky: true'`, 'it comes back on');
  await p.click('Backups');
  await p.wait(200);
  // Between one change and the next nobody opened the world: the first backup already has it.
  const copies = await p.js(`document.querySelectorAll('.list > li').length`);
  ok(copies === 1, 'a backup of the world before changing: ' + copies);
});
