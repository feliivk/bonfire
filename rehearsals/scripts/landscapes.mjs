// Where each server camps: an unused one is suggested, it is chosen and changed later.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { make, turnOn } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

const picked = `document.querySelector('.lands input:checked').closest('label').dataset.land`;
const shown = `document.querySelector('.camp .camp-lit').style.backgroundImage.match(/landscape\\/([a-z]+)\\/([a-z]+)/)?.slice(1).join(' ')`;
/** The images in view, for real and whole. */
const brokenImages = `(async () => {
  const urls = [...document.querySelectorAll('.lands img')].map(i => i.src);
  for (const e of document.querySelectorAll('.camp-dark, .camp-lit, .camp-air')) urls.push(getComputedStyle(e).backgroundImage.slice(5, -2));
  const bad = [];
  for (const src of urls) { const i = new Image(); i.src = src; try { await i.decode(); } catch { bad.push(src); } }
  return { all: urls.length, bad };
})()`;

await run({}, async (p, ok) => {
  const look = checkWidths(p, ok);
  await p.resize(1180, 740);
  const record = id => JSON.parse(readFileSync(join(p.dir, 'bonfire', 'servidores', id, 'bonfire.json'), 'utf8'));
  await make(p, 'First camp');
  ok(record('first-camp').land === 'bosque', 'the first one camps in the forest: ' + record('first-camp').land);

  await p.click('Create server');
  await p.text('Download of');
  ok(await p.js(picked) === 'nieve', 'the next one is offered another place: ' + await p.js(picked));
  ok(await p.js(shown) === 'nieve sol', 'and above it shows how it looks: ' + await p.js(shown));
  let seen = await p.js(brokenImages);
  ok(seen.all === 9 && !seen.bad.length, 'all the images load: ' + JSON.stringify(seen));
  await look('landscapes-create', [320, 414, 768, 1180, 1680]);
  await p.resize(1180, 740);

  // With the keyboard they are gone through like any other list.
  await p.js(`document.querySelector('.lands input:checked').focus()`);
  await p.key('ArrowRight', 'ArrowRight', 39);
  await p.wait(150);
  ok(await p.js(picked) === 'desierto' && await p.js(shown) === 'desierto sol', 'the arrow goes to the next one: ' + await p.js(shown));
  await p.shot('210-create-keyboard');
  await p.type('css:#name', 'The dunes');
  await p.click('css:.create [data-flame=cereza] input');
  await p.wait(200);
  ok(await p.js(`document.querySelector('.lands img').src.includes('/bosque/cereza')`), 'the postcards change their light with the fire');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.until(`document.querySelector('.camp-name .status span')?.textContent === 'Off'`, 'installed', 20000);
  ok(record('the-dunes').land === 'desierto', 'it is saved: ' + record('the-dunes').land);
  await turnOn(p);
  await p.wait(1000);
  await p.shot('211-desert');

  // It is changed later, and on the home page each one is in its place.
  await p.click('Servers');
  await p.wait(200);
  await p.right('css:.tile-open');
  await p.click('Name, look and group…');
  await p.until(`!!document.querySelector('.dialog .lands')`, 'the dialog');
  await p.wait(400);
  await look('landscapes-style', [320, 414, 1180]);
  await p.resize(1180, 740);
  await p.click('css:.lands [data-land=cueva] input');
  await p.wait(150);
  await p.shot('212-style');
  await p.click('Save');
  await p.until(`!document.querySelector('.dialog')`, 'saved');
  await p.wait(300);
  const dens = await p.js(`[...document.querySelectorAll('.den .camp-dark')].map(e => e.style.backgroundImage.match(/landscape\\/([a-z]+)/)[1]).join(' ')`);
  ok(dens === 'cueva desierto', 'each one in its place: ' + dens);
  await p.shot('213-home');

  // Going from one to another no gap is seen: the image was already there.
  await p.click('css:.tile-open');
  await p.wait(400);
  const gap = await p.js(`(async () => {
    const start = performance.now();
    performance.clearResourceTimings();
    [...document.querySelectorAll('.place')].find(e => e.innerText.includes('The dunes')).click();
    while (!${shown}?.startsWith('desierto')) await new Promise(requestAnimationFrame);
    await new Promise(r => setTimeout(r, 400));
    return performance.getEntriesByType('resource').filter(e => e.name.includes('/landscape/')).map(e => Math.round(e.duration));
  })()`);
  console.log('how long each landscape took to be asked for:', JSON.stringify(gap));
});
