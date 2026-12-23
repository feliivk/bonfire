// Inviting, turning on, people joining, the console and turning off.
import { run } from '../remote.mjs';
import { make, joinGame, addressOf } from '../steps.mjs';

await run({ env: { FAKE_WAIT: '900' } }, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'Friday world');
  await p.type('css:#invite', 'Ana');
  await p.click('Invite');
  await p.text('juego-');
  await p.wait(200);
  await p.shot('10-invite');
  ok(/^juego-[a-z2-7]{82}$/.test(await p.js(`document.querySelector('.code').innerText.trim()`)), 'the code has its shape');
  await p.click('css:.person');
  for (const n of ['Luis', 'Valentina de la Cruz']) { await p.type('css:#invite', n); await p.click('Invite'); await p.wait(250); }
  await p.click('css:.camp-head .btn-main');
  await p.until(`document.querySelector('.camp').dataset.light === 'low'`);
  await p.wait(500);
  await p.shot('11-turning-on');
  await p.until(`document.querySelector('.camp').dataset.light === 'high'`);
  const address = await addressOf(p), people = [];
  for (const n of ['Steve', 'Marta', 'Nico', 'Alex_1234567890']) people.push(await joinGame(address, n));
  await p.text('are playing');
  await p.wait(1200);
  await p.shot('12-playing', { full: true });
  await p.click('Turn off');
  await p.text('Turn off with people playing?');
  await p.wait(450);
  await p.shot('13-question');
  await p.click('Cancel');
  await p.gone('Turn off with people playing?');
  await p.click('Console');
  await p.text('For help');
  await p.type('css:.order input', 'time set day');
  await p.key('Enter', 'Enter', 13);
  await p.text('Unknown or incomplete');
  ok(await p.js(`document.querySelector('.order input').value`) === '', 'the command empties when it is sent');
  await p.key('ArrowUp', 'ArrowUp', 38);
  ok(await p.js(`document.querySelector('.order input').value`) === 'time set day', 'the arrow brings the previous command');
  await p.shot('14-console');
  await p.click('Servers');
  await p.wait(400);
  await p.shot('15-home-with-people');
  ok(await p.js(`document.querySelectorAll('.tile .camper').length`) === 2, 'two sit at its small fire');
  people.forEach(s => s.destroy());
});
