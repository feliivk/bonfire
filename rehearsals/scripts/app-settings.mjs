// The program's settings: reached from the gear, saved as they are touched and still there on
// reopening.
import { existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { answer, make, turnOn, windows } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

const saved = p => { try { return JSON.parse(readFileSync(join(p.dir, 'bonfire/ajustes.json'), 'utf8')); } catch { return {}; } };
const seen = (p, yes) => p.until(`document.visibilityState === '${yes ? 'visible' : 'hidden'}'`, yes ? 'it comes back' : 'it hides');
const gear = 'css:.camp-head [aria-label="Settings"]';
const ended = async p => { for (let i = 0; i < 300 && !p.ended(); i++) await p.wait(50); return p.ended(); };
/** What a drawing pixel measures, in screen dots. */
const pixel = `(() => { const land = document.querySelector('.camp-land'); return land.getBoundingClientRect().width / 960 * devicePixelRatio; })()`;
const whole = n => Math.abs(n - Math.round(n)) < 0.02;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await p.text('Play with your friends without touching the router.');
  ok(await p.js(`(r => r.right > innerWidth - 80 && r.top < 80)(document.querySelector('.camp-head .btn-icon').getBoundingClientRect())`), 'the gear is at the top right');
  await p.shot('180-welcome', { full: true });
  await checkWidths(p, ok)('welcome-settings', [320, 375, 414, 768]);
  await p.click(gear);
  await p.text('When you close it');
  await p.text('Free on the drive');
  await p.shot('181-settings-app', { full: true });
  await checkWidths(p, ok)('settings-app', [320, 375, 414, 768, 1180, 1920, 3840]);
  await p.resize(1180, 740);

  // The size: everything grows, and the drawing's pixels stay whole.
  const before = await p.js('devicePixelRatio');
  for (const size of ['90 %', '150 %', '125 %']) {
    await p.click(size);
    await p.until(`Math.abs(devicePixelRatio - ${before * parseInt(size) / 100}) < 0.01`, 'the size ' + size);
    await p.wait(150);
    const n = await p.js(pixel);
    ok(whole(n), `with ${size} a pixel of the drawing measures ${n} dots`);
  }
  ok(saved(p).zoom === 125, 'the size is saved');
  await p.shot('182-settings-large');

  await p.click('Moving drawings');
  await p.until(`getComputedStyle(document.querySelector('.spark div')).animationName === 'none'`, 'the fire is still');
  ok(saved(p).fire_moves === false, 'the still fire is saved');

  await p.click('Keep it awake');
  await p.wait(200);
  ok(saved(p).stay_awake === false, 'it is saved that the PC may sleep');
  await p.click('Keep it awake');
  await p.wait(200);
  ok(saved(p).stay_awake !== false, 'and that it may not');

  await p.click('Open when the PC turns on');
  await p.until(`[...document.querySelectorAll('.setting')].some(s => s.innerText.startsWith('Open when the PC turns on') && s.querySelector('.switch').checked)`, 'the switch is on');
  ok(existsSync(join(p.dir, 'Startup/bonfire.lnk')), 'leaves the shortcut where Windows opens it');
  await p.click('Open when the PC turns on');
  await p.wait(200);
  ok(!existsSync(join(p.dir, 'Startup/bonfire.lnk')), 'and removes it');

  // Another language mounts everything again, and a failure still has to be heard.
  await p.choose('#language', 'de');
  await p.until(`document.querySelector('h1').innerText === 'Einstellungen'`, 'in German');
  await p.choose('#language', 'en-US');
  await p.until(`document.querySelector('h1').innerText === 'Settings'`, 'and back in English');
  await p.until(`document.activeElement.id === 'language'`, 'the focus is still on the language');
  const inTheWay = join(p.dir, 'bonfire/ajustes.json.tmp');
  mkdirSync(inTheWay);
  await p.click('Keep it awake');
  await p.text('Couldn\'t save');
  await p.shot('182b-failure-after-language');
  rmSync(inTheWay, { recursive: true });
  await p.click('css:.toast button');
  await p.until(`!document.querySelector('.toast')`, 'the notice is closed');

  await p.click('Look for a new one');
  await p.text('There is no newer version');
  await p.key('Escape', 'Escape', 27);
  await p.gone('There is no newer version');
  await p.click('css:[aria-label="Close the settings"]');
  await p.text('Play with your friends without touching the router.');
});

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.text('Play with your friends without touching the router.');
  ok(await p.js(`getComputedStyle(document.querySelector('.spark div')).animationName === 'none'`), 'still quiet when opened again');
  const n = await p.js(pixel);
  ok(whole(n), `and the size too: a pixel measures ${n} dots`);
  await make(p, 'Friday world');
  await turnOn(p);

  // From the question it can also be chosen for good.
  windows(p, 'close');
  await p.text('Close bonfire?');
  await p.wait(300);
  await p.shot('183-close-always');
  await checkWidths(p, ok)('close-always', [320, 414]);
  await p.resize(1180, 740);
  await p.click('Always do what I choose now');
  await p.click('Hide');
  await seen(p, false);
  ok(saved(p).on_close === 'hide', 'remembers to hide');
  windows(p, 'menu 1000');
  await seen(p, true);

  windows(p, 'close');
  await seen(p, false);
  windows(p, 'menu 1004');
  await seen(p, true);
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'the second time it hides without asking');

  await p.click('css:.place-home');
  await p.shot('184-home-settings');
  await p.click(gear);
  ok(await p.js(`document.querySelector('.segments input:checked').parentElement.innerText`) === 'Hide', 'and the settings show it');

  // On minimizing it goes to the taskbar, and next to the clock if preferred.
  ok(await answer(p, 'minimize') === 'taskbar', 'it minimizes as always');
  windows(p, 'restore');
  await seen(p, true);
  await p.click('Next to the clock');
  await p.wait(200);
  ok(saved(p).minimize_to_tray === true, 'remembers to minimize next to the clock');
  ok(await answer(p, 'minimize') === 'clock', 'and from then on it goes there');
  windows(p, 'menu 1008');
  await seen(p, true);
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'without asking anything');

  await p.click('Turn off');
  await p.wait(200);
  windows(p, 'close');
  ok(await ended(p), 'with “Turn off” it turns off and closes by itself');
});
