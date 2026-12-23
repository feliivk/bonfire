// Who has played: kicking, banning and giving someone back what they lost.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { turnOff, make, turnOn, joinGame, addressOf } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

await run({}, async (p, ok) => {
  const look = checkWidths(p, ok);
  const home = join(p.dir, 'bonfire', 'servidores', 'friday-world', 'servidor');
  const orders = () => existsSync(join(home, 'orders.txt')) ? readFileSync(join(home, 'orders.txt'), 'utf8') : '';
  const row = name => `[...document.querySelectorAll('.person')].find(e => e.querySelector('strong').textContent.startsWith('${name}'))`;
  const says = name => p.js(`${row(name)}?.querySelector('.small').textContent`);
  const seen = (name, text) => p.until(`${row(name)}?.querySelector('.small').textContent.startsWith(${JSON.stringify(text)})`, `${name}: ${text}`);
  const toggle = name => p.js(`${row(name)}.click()`);
  const free = text => p.js(`![...document.querySelectorAll('.person-more button')].find(b => b.innerText === '${text}').disabled`);

  await p.resize(1180, 740);
  await make(p, 'Friday world');
  await p.click('Players');
  await p.text('Nobody yet');
  await p.wait(200);
  await p.shot('200-nobody-has-played');
  await turnOn(p);
  await p.click('Friends');
  const address = await addressOf(p);
  await p.click('Players');

  // Marta plays for a while, a backup is made and then she loses everything.
  const visit = async (name, words) => {
    const s = await joinGame(address, name);
    await seen(name, 'Playing');
    s.write(words + '\n');
    await p.wait(100);
    s.destroy();
    await p.until(`!${row(name)}.querySelector('.small').textContent.startsWith('Playing')`, name + ' left');
  };
  // The owner played before from their other PC, with an invite. On this one it could be whoever
  // came to visit, so it is asked.
  await p.click('Friends');
  await p.type('css:#invite', 'Notebook');
  await p.click('Invite');
  await p.wait(250);
  await p.click('Players');
  const other = await joinGame(address, 'Steve', '127.77.0.1');
  await seen('Notebook', 'Playing');
  other.destroy();
  await p.until(`!${row('Notebook')}.querySelector('.small').textContent.startsWith('Playing')`, 'Notebook left');
  const steve0 = await joinGame(address, 'Steve');
  await p.click('Friends');
  await p.text('“Steve” joined from this PC, and also joins with Notebook\'s invitation.');
  ok(!orders().includes('op Steve'), 'until it is said, nobody is the operator');
  await p.wait(200);
  await p.shot('200c-already-had-invitation', { full: true });
  await look('already-had-invitation', [320, 414]);
  await p.click('“Steve” is me');
  await p.gone('Notebook\'s invitation');
  await p.wait(300);
  ok(orders().split('\n').filter(o => o === 'op Steve').length === 1, 'gives the permission once');
  steve0.destroy();
  await p.click('Players');
  await visit('Steve', 'hello');
  await visit('Marta', 'hello');
  // Another account on this same PC may be theirs or belong to someone who came to visit.
  await p.click('Friends');
  await p.text('“Marta” joined from this PC, and the operator is “Steve”.');
  await p.wait(200);
  await p.shot('200b-another-account', { full: true });
  await look('another-account', [320, 414]);
  await p.click('Backups');
  await p.click('Make a backup');
  await p.until(`document.querySelectorAll('.list .item').length === 1`, 'the backup');
  await p.click('Players');
  await visit('Marta', 'die');
  let marta = await joinGame(address, 'Marta');
  const nico = await joinGame(address, 'Nico'), steve = await joinGame(address, 'Steve');
  await seen('Steve', 'Playing');
  ok((await p.js(`${row('Steve')}.innerText`)).includes('(you)'), 'says which one is you');
  ok((await p.js(`${row('Marta')}.innerText`)).includes('2 h 30 min in total'), 'how long they have played: ' + await p.js(`${row('Marta')}.innerText`));

  await toggle('Marta');
  await p.text('Give them their things back');
  await p.wait(250);
  await p.shot('201-players');
  await look('players', [320, 414, 768]);
  await p.click('Choose a backup');
  await p.text('Now: level 0, carrying nothing.');
  await p.wait(350);
  await p.shot('202-give-back');
  await p.click('See everything they were carrying');
  await p.wait(100);
  await look('give-back', [320, 414]);
  await p.click('Take out and give back');
  await p.until(`!document.querySelector('.dialog')`, 'given back', 15000);
  ok(orders().includes('kick Marta Your things are being given back to you'), 'the game says why they leave');
  await seen('Marta', 'Played today');
  await p.text('You gave them back today');

  // It can be undone: what they were carrying just before shows up in the same list.
  await p.click('Choose a backup');
  await p.text('Before the last time they were given back');
  await p.key('Escape', 'Escape', 27);
  await p.until(`!document.querySelector('.dialog')`, 'closed');

  await toggle('Nico');
  await p.click('Kick');
  await seen('Nico', 'Played today');
  await p.click('Ban');
  await p.text('Ban Nico?');
  await p.wait(300);
  await p.shot('203-ban');
  await p.click('css:.dialog .btn-danger');
  await seen('Nico', 'Can\'t join');
  ok(JSON.parse(readFileSync(join(home, 'banned-players.json'), 'utf8')).some(b => b.name === 'Nico'), 'they are in the game\'s list');
  await p.wait(200);
  await p.shot('204-banned');
  await p.click('Lift the ban');
  await seen('Nico', 'Played today');

  await toggle('Steve');
  ok(!(await p.js(`document.querySelector('.person-more').innerText`)).includes('Ban'), 'you cannot ban yourself');
  await p.text('Get your things back');
  for (const s of [marta, nico, steve]) s.destroy();
  await seen('Steve', 'You played today');

  await toggle('Marta');
  await turnOff(p);
  await p.text('turn on the server first');
  ok(!await free('Ban') && await free('Choose a backup'), 'off, things can be given back but nobody can be banned');
  await look('players-off', [320]);
});
