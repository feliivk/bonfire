// World backups: making them while playing, going back to one, how often they are made and what
// happens when it cannot be done.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { turnOff, make, turnOn } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'Friday world');
  await p.click('Backups');
  await p.text('There are none yet');
  await p.shot('75-backups-empty');
  await turnOn(p);
  await p.click('Make a backup');
  await p.text('Made by you');
  await p.wait(300);
  await p.shot('76-backups-on');
  ok(await p.js(`[...document.querySelectorAll('.item .btn')].find(b => b.innerText.includes('Go back')).disabled`), 'while on, there is no going back');
  await turnOff(p);
  await p.click('Go back to this one');
  await p.text('Go back to this backup?');
  await p.wait(350);
  await p.shot('77-go-back');
  await p.click('css:.dialog .btn-main');
  await p.text('Before a change');
  // The backup from before shows up in the list while the return is still going on.
  await p.until(`!document.querySelector('dialog[open]')`, 'the question closes when it finishes');
  await p.wait(200);
  await p.shot('78-backups');
  await p.choose('#backup-hours', '24');
  ok(await p.js(`document.querySelector('#backup-hours').value`) === '24', 'how often is chosen');
  const all = await p.js(`document.querySelectorAll('.list .item').length`);
  await p.click('css:.list .item .btn-icon');
  await p.wait(350);
  await p.click('css:.dialog .btn-danger');
  await p.until(`document.querySelectorAll('.list .item').length === ${all - 1}`, 'one fewer');

  // With a world file that cannot be read there is no backup: it says why, and even so it is
  // possible to go back to a good one.
  const home = join(p.dir, 'bonfire', 'servidores', 'friday-world', 'servidor');
  const world = join(home, readdirSync(home).find(f => existsSync(join(home, f, 'level.dat'))));
  writeFileSync(join(world, 'level.dat'), 'another world');
  const part = join(world, 'region', 'r.0.0.mca');
  execFileSync('icacls', [part, '/deny', '*S-1-1-0:(RD)'], { stdio: 'ignore' });
  await p.click('Make a backup');
  await p.until(`!!document.querySelector('.toast, .notice')`, 'says why it could not', 20000);
  await p.wait(200);
  await p.shot('79-backup-failed');
  console.log('the backup failed:', await p.js(`document.querySelector('.toast, .notice').innerText`));
  await p.js(`document.querySelectorAll('.toast .btn').forEach(b => b.click())`);
  await p.click('Go back to this one');
  await p.text('Go back to this backup?');
  await p.click('css:.dialog .btn-main');
  await p.text('Go back anyway?', 20000);
  await p.wait(300);
  await p.shot('79b-go-back-anyway');
  await checkWidths(p, ok)('go-back-anyway', [320]);
  await p.click('css:.dialog .btn-main');
  await p.gone('Go back anyway?', 20000);
  await p.wait(400);
  await p.shot('79c-set-aside');
  console.log('afterwards:', await p.js(`document.querySelector('.dialog')?.innerText`));
  ok(readFileSync(join(world, 'level.dat'), 'utf8') !== 'another world', 'the world of the backup comes back');
});
