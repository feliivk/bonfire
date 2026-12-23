// Servers as instances: icon, group, copy, export and delete.
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, make, pick, turnOn } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  const root = join(p.dir, 'bonfire', 'servidores');
  const record = id => JSON.parse(readFileSync(join(root, id, 'bonfire.json'), 'utf8'));
  const tiles = () => p.js(`[...document.querySelectorAll('.tile strong')].map(e => e.innerText).join(', ')`);
  await make(p, 'Fridays');
  await make(p, 'Nico tests', { flame: 'alma', kind: 'Fabric', version: '26.3' });
  await p.click('Servers');
  await p.wait(300);
  ok(await tiles() === 'Fridays, Nico tests', 'both are on the home page: ' + await tiles());
  await p.shot('30-home');

  // The menu: with the right button, and with the keyboard.
  await p.right('css:.tile-open');
  await p.until(`!!document.querySelector('.menu')`, 'menu');
  await p.wait(100);
  await p.shot('31-menu');
  await p.key('ArrowDown', 'ArrowDown', 40);
  ok(await p.js(`document.activeElement.innerText.includes('Name, look and group')`), 'the arrows go through the menu: ' + await p.js('document.activeElement.innerText'));
  await p.key('Escape', 'Escape', 27);
  await p.gone('Create shortcut');

  // Name, look and group.
  await p.right('css:.tile-open');
  await p.click('Name, look and group');
  await p.until(`!!document.querySelector('.looks')`);
  await p.wait(350);
  await p.shot('32-style');
  await p.type('css:#new-name', 'Zombie night');
  await p.click('css:.looks label:nth-child(4)');
  await p.type('css:#group', 'School friends');
  await p.click('Save');
  await p.text('School friends');
  await p.wait(300);
  await p.shot('33-with-group');
  ok(record('fridays').name === 'Zombie night' && record('fridays').group === 'School friends', 'it is saved');
  ok(await p.js(`!!document.querySelector('.den-icon')`), 'the new icon is at its fire');

  // An image of one's own.
  writeFileSync(join(p.dir, 'mine.png'), Buffer.from(await p.js(`(() => { const c = document.createElement('canvas'); c.width = 200; c.height = 120; const x = c.getContext('2d'); x.fillStyle = 'teal'; x.fillRect(0, 0, 200, 120); x.fillStyle = 'gold'; x.fillRect(70, 30, 60, 60); return c.toDataURL('image/png').split(',')[1]; })()`), 'base64'));
  await p.click('css:.tile:nth-child(1) .tile-foot .btn-quiet');
  await p.click('Name, look and group');
  pick(p, join(p.dir, 'mine.png'));
  await p.click('css:.looks + .row .btn');
  await p.until(`!!document.querySelector('.looks img.smooth')`, 'my image');
  await p.wait(200);
  await p.shot('34-my-image');
  await p.click('Save');
  await p.wait(400);
  ok(existsSync(join(root, 'fridays', 'icono.png')) || JSON.stringify(record('fridays').icon).includes('picture') || typeof record('fridays').icon === 'object', 'the image is saved: ' + JSON.stringify(record('fridays').icon));

  // Folding the group and renaming it.
  await p.click('css:.group-name');
  await p.wait(250);
  ok(await p.js(`document.querySelectorAll('.tile').length`) === 1, 'folded, theirs are not seen');
  await p.click('css:.group-name');
  await p.click('css:.group-head .btn-icon');
  await p.type('css:#group-name', 'Fridays');
  await p.click('Save');
  await p.until(`document.querySelector('.group-name').innerText.includes('Fridays')`, 'group with another name');

  // Copy.
  await p.right('css:.tile-open');
  await p.click('Duplicate…');
  await p.wait(350);
  await p.shot('35-copy');
  await p.type('css:#copy-name', 'Test zombies');
  await p.click('css:.dialog .btn-main');
  await isOff(p, 'copied');
  await p.text('Copied from');
  await p.shot('36-copied');
  ok(record('test-zombies').group === 'Fridays', 'the copy stays in its group');

  // Exporting, and bringing it back in.
  const zip = join(p.dir, 'zombies.zip');
  await p.click('Servers');
  await p.right('css:.tile-open');
  await p.click('Export');
  await p.wait(350);
  await p.shot('37-export');
  pick(p, zip);
  await p.click('css:.dialog .btn-main');
  await p.text('Everything is in “zombies.zip”', 20000);
  await p.shot('38-exported');
  ok(existsSync(zip), 'the file exists');
  await p.click('Close');
  await p.click('Create server');
  await p.click('Import');
  pick(p, zip);
  await p.click('Choose a file');
  await p.text('A copy is made');
  await p.shot('39-bring-exported', { full: true });
  await p.type('css:#name', 'Back again');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await isOff(p, 'imported');

  // Turning on from the home page and deleting.
  await p.click('Servers');
  await p.click('Turn on Back again');
  await p.until(`!!document.querySelector('.tile .fire') || !!document.querySelector('.tile .spark')`, 'its fire');
  await p.until(`[...document.querySelectorAll('.tile')].find(t => t.innerText.includes('Back again')).querySelector('.status').dataset.tone === 'on'`, 'on', 20000);
  await p.wait(900);
  await p.shot('40-home-on');
  await p.wait(300);
  await p.click('Turn off Back again');
  await p.until(`[...document.querySelectorAll('.tile')].find(t => t.innerText.includes('Back again')).querySelector('.status').innerText === 'Off'`, 'off', 20000);
  await p.click('Options for Back again');
  ok(await p.js(`[...document.querySelectorAll('.menu button')].map(b => b.innerText).join(', ')`), 'menu with the button');
  await p.key('Escape', 'Escape', 27);
  await p.shot('41-home-end', { full: true });
});
