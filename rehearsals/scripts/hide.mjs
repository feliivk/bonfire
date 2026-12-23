// Closing with something running: hiding next to the clock, coming back, turning off and finishing
// whatever is half done.
import { spawn } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { out, program, run } from '../remote.mjs';
import { answer, make, turnOn, joinGame, addressOf, windows } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

const seen = (p, yes) => p.until(`document.visibilityState === '${yes ? 'visible' : 'hidden'}'`, yes ? 'it comes back' : 'it hides');
const close = async p => { windows(p, 'close'); await p.text('Close bonfire?'); await p.wait(300); };
const hide = async p => { await close(p); await p.click('Hide'); await seen(p, false); };
const ended = async (p, ms = 20000) => { for (let i = 0; i < ms / 50 && !p.ended(); i++) await p.wait(50); return p.ended(); };
/** The menu items have consecutive numbers, and a new one is made each time. */
const menu = (times, piece) => `menu ${1000 + 4 * (times - 1) + piece}`;
const OPEN = 0, LEAVE = 2;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'Friday world');
  await turnOn(p);
  const address = await addressOf(p), steve = await joinGame(address, 'Steve');
  await p.text('Steve is playing');

  await close(p);
  ok(await p.js(`document.querySelector('dialog').innerText.includes('One person is playing, and they will be disconnected.')`), 'warns about who is playing');
  await p.shot('170-close');
  await checkWidths(p, ok)('close', [320, 414]);
  await p.click('Cancel');
  await p.gone('Close bonfire?');
  ok(await answer(p, 'alt') === '1', 'releasing Alt does not stop the page');

  // "Close window" from the taskbar, with it minimized: it asks again.
  ok(await answer(p, 'minimize') === 'taskbar', 'it minimizes');
  await close(p);
  ok(await answer(p, 'where') === 'shown', 'the question is shown');
  await p.click('Cancel');
  await p.gone('Close bonfire?');

  // With another dialog in view, the question comes up on top.
  await p.click('css:.brand');
  await p.text('There is no newer version');
  await close(p);
  ok(await p.js(`document.querySelectorAll('dialog[open]').length`) === 2, 'asks even with another dialog open');
  await p.shot('170-close-on-top');
  await p.click('Cancel');
  await p.gone('Close bonfire?');
  await p.key('Escape', 'Escape', 27);
  await p.until(`!document.querySelector('dialog')`, 'everything closed');

  await hide(p);
  await p.wait(500);
  (await joinGame(address, 'Marta')).destroy();
  ok(!steve.destroyed, 'hidden, the game goes on');
  windows(p, menu(1, OPEN));
  await seen(p, true);
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'it comes back without the question');
  await p.text('Steve is playing');

  // Opening bonfire again brings back the hidden one.
  await hide(p);
  const again = spawn(program, [p.dir], { stdio: 'ignore' });
  const code = await new Promise(r => again.on('exit', r));
  await seen(p, true);
  ok(code === 0, 'the second one gives way to the first');

  // With people inside, the icon's menu asks too.
  await hide(p);
  windows(p, menu(3, LEAVE));
  await seen(p, true);
  await p.text('Close bonfire?');
  await p.click('Turn off and close');
  ok(await ended(p), 'turns off and closes');
  steve.destroy();
});

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('Friday world');
  await turnOn(p);
  const address = await addressOf(p);
  // When the PC is shutting down, Windows asks each program whether it can.
  await hide(p);
  windows(p, 'shut-down');
  ok(await ended(p), 'saves and closes by itself');
  ok(readFileSync(join(p.dir, 'window-said.txt'), 'utf8') === '0', 'asks Windows to wait');
  ok(await joinGame(address, 'Nobody').then(() => false, () => true), 'the server is gone');
  const home = join(p.dir, 'bonfire/servidores'), [id] = readdirSync(home);
  const last = JSON.parse(readFileSync(join(home, id, 'actividad.json'), 'utf8'))[0];
  ok(JSON.stringify(last.what).includes('Off'), 'and it was turned off well: ' + JSON.stringify(last.what));
});

// When the PC starts, Windows opens it already hidden.
await run({ fresh: false, args: [join(out, 'hide'), '--escondido'] }, async (p, ok) => {
  await p.wait(1200);
  ok(await p.js('document.visibilityState') === 'hidden', 'it is not seen when it opens');
  const again = spawn(program, [p.dir, '--escondido'], { stdio: 'ignore' });
  ok(await new Promise(r => again.on('exit', r)) === 0, 'if it was already there, the second one leaves');
  await p.wait(300);
  ok(await p.js('document.visibilityState') === 'hidden', 'and does not show it');
  windows(p, menu(1, OPEN));
  await seen(p, true);
  await p.resize(1180, 740);
  await p.click('Friday world');
  await turnOn(p);
  await p.shot('171-after-hiding');
});

// If the browser crashes, the X still works: Windows asks instead of the page.
await run({ fresh: false }, async (p, ok) => {
  await p.click('Friday world');
  await turnOn(p);
  const address = await addressOf(p);
  p.crash();
  await p.wait(500);
  windows(p, 'close');
  ok(await ended(p), 'with the page down it also saves and closes');
  ok(p.log().includes('warning: The window stopped working.'), 'and it asks first');
  ok(await joinGame(address, 'Nobody').then(() => false, () => true), 'the server is gone');
});

// With a change half done, it is finished first.
await run({ fresh: false, env: { REHEARSAL_SLOW: '80' } }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('Friday world');
  await p.click('Settings');
  await p.click('General');
  await p.text('It uses Paper 26.3');
  await p.choose('.settings select[aria-label="New version"]', '26.4.1');
  await p.click('Update');
  await p.text('Change to 26.4.1?');
  await p.click('css:.dialog .btn-main');
  await p.until(`document.querySelector('.track')`, 'it starts');
  await close(p);
  ok(await p.js(`document.querySelector('dialog').innerText.includes('First, what Friday world is doing gets finished.')`), 'warns about what is half done');
  await p.shot('171-close-halfway');
  await p.click('Close');
  ok(await ended(p), 'finishes it and closes');
  const home = join(p.dir, 'bonfire/servidores'), [id] = readdirSync(home);
  const { version, build } = JSON.parse(readFileSync(join(home, id, 'bonfire.json'), 'utf8'));
  ok(version === '26.4.1' && build !== null, 'and it is complete: ' + version);
});
