// A server's pages, at all widths and with their contrasts.
import { run, say } from '../remote.mjs';
import { make, turnOn, joinGame, addressOf } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

await run({}, async (p, ok) => {
  const look = checkWidths(p, ok);
  await p.resize(1180, 740);
  await make(p, 'Friday world');
  await p.type('css:#invite', 'Valentina de la Cruz Montenegro');
  await p.click('Invite');
  await p.text('juego-');
  await p.wait(550);
  await p.click('Plugins');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'plugins');
  await look('add', [320, 768]);
  await p.type('css:#search', 'voice');
  await p.until(`document.querySelectorAll('.hit').length === 1`, 'the voice one');
  await p.click('css:.hit');
  await p.until(`!document.querySelector('.dialog .btn-main').disabled && !document.querySelector('.prose').innerText.includes(${JSON.stringify(say('Reading'))})`, 'its sheet');
  await p.wait(350);
  await look('sheet', [320]);
  await p.click('css:.dialog .btn-main');
  await p.until(`!document.querySelector('.dialog')`, 'added');
  await p.click('Installed');
  await p.wait(200);
  await look('installed', [320, 768]);
  await turnOn(p);
  await p.click('Friends');
  const address = await addressOf(p), people = [];
  for (const n of ['Steve', 'Marta', 'Nico', 'Alex_1234567890', 'Pau', 'Eva', 'Leo']) people.push(await joinGame(address, n));
  await p.text('are playing');
  await look('friends', [320, 414, 768, 1680, 2400]);
  const high = () => p.js(`document.querySelector('.camp').getBoundingClientRect().height`);
  ok(await high() > 200, 'with the friends, the whole camp');
  await p.click('Players');
  await p.until(`document.querySelectorAll('.person').length === 7`, 'all seven');
  await look('seven-players', [320, 1680]);
  await p.click('Backups');
  await p.wait(200);
  await look('backups', [320]);
  await p.click('Console');
  await p.wait(200);
  await look('console', [320, 375, 768, 1180, 1680, 2400]);
  ok(await high() < 110, 'elsewhere it shrinks: ' + await high());
  await p.click('Settings');
  for (const [name, shots] of [['General', [320, 414]], ['Schedule', [320]], ['Launch', [320, 768]], ['server.properties', [320]]]) {
    await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === ${JSON.stringify(say(name))}).click()`);
    await p.wait(300);
    if (name === 'Schedule') { await p.click('css:.settings .switch'); await p.wait(150); }
    await look(name.toLowerCase().replace('.', '-'), shots);
  }
  people.forEach(s => s.destroy());
});
