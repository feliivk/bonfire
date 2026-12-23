// What goes wrong: a damaged download, a server that does not start and one that crashes.
import { rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, turnOff, make, turnOn, state } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  writeFileSync(join(p.dir, 'broken'), '');
  await p.click('Create server');
  await p.text('Download of Minecraft');
  await p.type('css:#name', 'It breaks');
  await p.click('css:.summary .btn-main');
  await p.wait(200);
  await p.shot('90-not-accepted');
  ok(await p.js(`document.activeElement.type`) === 'checkbox', 'goes to the box that is missing');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.until(`${state} === 'Not installed'`, 'not installed', 20000);
  await p.wait(200);
  await p.shot('91-not-installed');
  console.log('not installed:', await p.js(`document.querySelector('.notice').innerText`));
  rmSync(join(p.dir, 'broken'));
  await p.wait(150);
  await p.click('Try again');
  await isOff(p, 'installed on trying again');
  await p.wait(550);

  const files = join(p.dir, 'bonfire', 'servidores', 'it-breaks', 'servidor');
  writeFileSync(join(files, 'fail.txt'), 'java.lang.UnsupportedClassVersionError: something odd');
  await p.click('css:.camp-head .btn-main');
  await p.until(`${state} === 'Crashed'`, 'crashed', 20000);
  await p.wait(200);
  await p.shot('92-does-not-start');
  console.log('does not start:', await p.js(`document.querySelector('.notice').innerText`));
  ok(await p.js(`document.querySelectorAll('.toast').length`) === 0, 'it is not told twice');
  await p.click('See the console');
  await p.wait(300);
  await p.shot('93-console-with-errors');
  await p.click('Warnings and errors');
  await p.wait(200);
  ok(await p.js(`[...document.querySelectorAll('.log [data-level]')].every(e => ['warn', 'error'].includes(e.dataset.level))`), 'only warnings and errors');
  rmSync(join(files, 'fail.txt'));
  await p.wait(550);
  await turnOn(p);

  await p.type('css:.console .order .input', 'crash');
  await p.key('Enter', 'Enter', 13);
  await p.until(`${state} !== 'On, nobody playing'`, 'down');
  await p.until(`${state} === 'On, nobody playing'`, 'on again', 20000);
  await p.wait(550);

  // The arrows bring back what was already typed, and going down returns what was half typed.
  const order = `document.querySelector('.console .order .input').value`;
  const arrow = way => p.key('Arrow' + way, 'Arrow' + way, way === 'Up' ? 38 : 40);
  await p.type('css:.console .order .input', 'say ho');
  await arrow('Down');
  ok(await p.js(order) === 'say ho', 'going down without having gone up deletes nothing');
  await arrow('Up');
  ok(await p.js(order) === 'crash', 'going up brings the last one');
  await arrow('Up');
  await arrow('Down');
  ok(await p.js(order) === 'say ho', 'and going down brings back what was being typed: ' + await p.js(order));
  await turnOff(p);

  // A site that does not answer is not confused with one that has nothing.
  await make(p, 'No answer', { kind: 'Fabric', version: '26.3' });
  const down = join(p.dir, 'down');
  const back = async () => { rmSync(down); await p.wait(120); };
  const fall = async () => { writeFileSync(down, ''); await p.wait(120); };
  await fall();
  await p.click('Mods');
  await p.text('Try again');
  await p.wait(200);
  await p.shot('94-search-without-answer');
  await checkWidths(p, ok)('no-answer', [320]);
  await back();
  await p.click('Try again');
  await p.until(`document.querySelectorAll('button.hit').length > 0`, 'results on trying again');
  await fall();
  await p.click('css:button.hit');
  await p.text('Couldn\'t look them up');
  await p.wait(350);
  await p.shot('95-sheet-without-answer');
  await back();
  await p.click('css:.dialog .link');
  await p.until(`document.querySelector('#mod-version')?.value`, 'versions on trying again');
  await p.key('Escape', 'Escape', 27);
  await p.until(`!document.querySelector('.dialog')`, 'closed');
});
