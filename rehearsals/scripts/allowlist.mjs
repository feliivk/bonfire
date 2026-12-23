// The allowlist: whoever is left out gets in with one click, and it is changed in Settings.
import net from 'node:net';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { turnOff, make, turnOn, joinGame, addressOf } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

/** Gets to the door and is left out. */
const knock = (address, name) => new Promise((r, j) => {
  const [host, port] = address.split(':');
  const s = net.connect(+port, host, () => s.write(name + '\n'));
  s.resume();
  s.on('error', j);
  s.on('close', r);
});

await run({}, async (p, ok) => {
  const look = checkWidths(p, ok);
  await p.resize(1180, 740);
  await make(p, 'Friday world');
  const group = name => p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`);
  const inside = () => p.js(`[...document.querySelectorAll('.names li > span')].map(e => e.innerText).join()`);
  await p.click('Settings');
  await group('Server');
  await p.click('Allowlist');
  await p.text('Who is in the list');
  ok(await p.js(`document.querySelector('#list').disabled`), 'off, it cannot be changed');
  await turnOn(p);
  await p.until(`!document.querySelector('#list').disabled`, 'it can be changed');

  await p.click('Friends');
  const address = await addressOf(p);
  await knock(address, 'Steve_1');
  await p.text('You couldn\'t join');
  await p.wait(200);
  await p.shot('130-left-out');
  await look('left-out', [320]);
  await p.click('Let them in');
  await p.gone('You couldn\'t join');
  const steve = await joinGame(address, 'Steve_1');
  await p.text('Steve_1 joined');
  await knock(address, 'Stranger');
  await p.text('You couldn\'t join');
  await p.click('Not now');
  await p.gone('You couldn\'t join');

  await p.click('Settings');
  await group('Server');
  await p.until(`document.querySelectorAll('.names li').length === 1`, 'who is there');
  await p.type('css:#list', 'Marta');
  await p.key('Enter', 'Enter', 13);
  await p.until(`document.querySelectorAll('.names li').length === 2`, 'two in the list');
  ok(await inside() === 'Marta,Steve_1', 'in order: ' + await inside());
  ok(await p.js(`document.querySelector('#list').value`) === '', 'the field ends up empty');
  await p.type('css:#list', 'Nobody');
  await p.click('Add');
  await p.text('didn\'t find “Nobody”');
  await p.js(`document.querySelector('.names').scrollIntoView({ block: 'center' })`);
  await p.wait(100);
  await p.shot('131-allowlist');
  await look('allowlist', [320]);
  await p.click('Remove Marta from the list');
  await p.until(`document.querySelectorAll('.names li').length === 1`, 'one fewer');
  ok(!readFileSync(join(p.dir, 'bonfire', 'servidores', 'friday-world', 'servidor', 'whitelist.json'), 'utf8').includes('Marta'), 'Minecraft took her out of its file');
  // Whoever changed account appears twice in the file, and once in the window. The one with a 3 is
  // from when accounts were not checked: it is no use to anyone, and is not counted.
  const folder = join(p.dir, 'bonfire', 'servidores', 'friday-world', 'servidor');
  const file = join(folder, 'whitelist.json');
  const [old, zoe, other] = ['3000', '4000', '4001'].map((kind, i) => `0000000${i}-0000-${kind}-8000-000000000000`);
  const all = [...JSON.parse(readFileSync(file, 'utf8')), { uuid: other, name: 'steve_1' }, { uuid: old, name: 'Zoe' }, { uuid: zoe, name: 'Zoe' }];
  writeFileSync(join(folder, 'usercache.json'), JSON.stringify([{ uuid: zoe, name: 'Zoe' }]));
  writeFileSync(file, JSON.stringify(all));
  await p.until(`document.querySelectorAll('.names li').length === 2`, 'two and not four');
  await p.type('css:#list', 'Marta');
  await p.key('Enter', 'Enter', 13);
  await p.until(`document.querySelectorAll('.names li').length === 3`, 'one more');
  ok(await inside() === 'Marta,Steve_1,Zoe', 'each one once: ' + await inside());
  await p.click('css:.toast button');
  await p.until(`!document.querySelector('.toast')`, 'without the earlier notice');
  await p.click('Remove Zoe from the list');
  await p.until(`document.querySelectorAll('.names li').length === 2`, 'and it is removed');
  ok(readFileSync(file, 'utf8').includes(old), 'the one that is not valid stays in the file, without getting in the way');
  steve.destroy();
  await p.text('nobody playing');
  await turnOff(p);
});
