// Changing the startup command and server.properties without opening any file.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { turnOff, make, turnOn } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'A mi manera', { flame: 'lavanda' });
  const files = join(p.dir, 'bonfire', 'servidores', 'a-mi-manera', 'servidor');
  const go = async name => { await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`); await p.wait(150); };
  const write = async (field, text) => { await p.type('css:#' + field, text); await p.key('Tab', 'Tab', 9); await p.wait(250); };
  const command = () => p.js(`document.querySelector('.command code').innerText`);
  await p.click('Settings');
  await go('Launch');
  await p.shot('80-startup', { full: true });
  ok((await command()).includes('-Xmx'), 'the whole command is shown');

  // A Java that does not exist is not saved, and it says why.
  await write('startup-java', 'C:\\does\\not\\exist\\java.exe');
  await p.text('There is no Java there');
  await p.shot('81-java-wrong');
  ok(await p.js(`document.querySelector('#startup-java').value`) === '', 'what was there comes back');
  await p.js(`document.querySelector('.toast .btn')?.click()`);

  await write('startup-jvm', '-XX:+UseZGC -Dmy.option="with space"');
  // bonfire sets the world: said twice, there would be no telling which.
  await write('startup-args', '--world-dir other');
  await p.text('Remove “--world-dir other”');
  ok(await p.js(`document.querySelector('#startup-args').value`) === '', 'the world is not changed from there');
  await p.js(`document.querySelector('.toast .btn')?.click()`);
  await write('startup-args', '--safeMode --bonusChest');
  ok((await command()).includes('-XX:+UseZGC'), 'the command changes: ' + await command());
  await p.shot('82-own-startup', { full: true });
  await turnOn(p);
  const args = readFileSync(join(files, 'arguments.txt'), 'utf8').split('\n');
  ok(args.includes('-XX:+UseZGC') && args.includes('-Dmy.option=with space'), 'it turns on like that');
  ok(args.slice(-2).join(' ') === '--safeMode --bonusChest', 'the arguments go at the end: ' + args.slice(-3).join(' '));
  await turnOff(p);
  await p.click('Go back to the recommended');
  await p.until(`document.querySelector('#startup-jvm').value === '' && document.querySelector('#startup-args').value === ''`, 'everything as it came');

  // The properties: first the switches, with their name and their key.
  await go('server.properties');
  await p.wait(200);
  await p.shot('83-properties', { full: true });
  const kinds = await p.js(`[...document.querySelectorAll('.settings .setting')].map(s => s.querySelector('.switch') ? 0 : 1)`);
  ok(kinds.length > 20 && kinds.join('') === [...kinds].sort().join(''), `${kinds.length} properties, the switches first`);
  const line = key => readFileSync(join(files, 'server.properties'), 'utf8').match(new RegExp('^' + key.replace(/\./g, '\\.') + '=(.*)$', 'm'))?.[1]?.trim();
  await p.type('css:#filter', 'flight');
  await p.wait(200);
  await p.shot('84-filtered');
  const before = line('allow-flight');
  await p.click('css:.settings .switch');
  await p.wait(300);
  ok(['true', 'false'].includes(line('allow-flight')) && line('allow-flight') !== before, `the switch writes the file: ${before} → ${line('allow-flight')}`);
  await p.type('css:#filter', 'rcon.password');
  await p.wait(200);
  ok(await p.js(`document.querySelector('.settings .setting input')?.type`) === 'password', 'passwords are not shown');
  await p.type('css:#filter', 'zzzz');
  await p.text('No properties match “zzzz”');
  ok(existsSync(files), 'it is still in its place');
});
