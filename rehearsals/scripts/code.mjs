// Joining with a friend's code, from start to finish and over the internet.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';

await run({ env: { REHEARSAL_NETWORK: 'internet', REHEARSAL_FRIEND: '27481' } }, async (p, ok) => {
  await p.resize(1180, 740);
  const file = join(p.dir, 'code.txt');
  for (let i = 0; i < 400 && !existsSync(file); i++) await p.wait(100);
  const code = readFileSync(file, 'utf8').trim();
  await p.click('Join with a code');
  await p.wait(200);
  await p.shot('145-enter');
  // As it arrives: inside a message and with text around it.
  await p.type('css:#code', `Join my server: ${code}`);
  await p.key('Enter', 'Enter', 13);
  await p.text('The code is now tied to this PC', 40000);
  await p.wait(500);
  await p.shot('146-inside', { full: true });
  await p.click('Got it');
  await p.gone('The code is now tied to this PC');
  ok(await p.js(`document.querySelector('h1').innerText`) === 'Isle of Marta', 'it is their server');
});
