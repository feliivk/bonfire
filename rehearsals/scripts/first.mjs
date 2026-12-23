// The first time it is opened: home page, creating a server from scratch and installing it.
import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, opened } from '../steps.mjs';

await run({ env: { REHEARSAL_SLOW: '40' } }, async (p, ok) => {
  await p.text('Play with your friends');
  await p.resize(1180, 740);
  await p.shot('01-home');
  ok(await p.js('document.fonts.check("22px \\"Departure Mono\\"") && document.fonts.check("16px \\"Instrument Sans\\"")'), 'the fonts load');
  await p.click('Create server');
  await p.text('How you want to play');
  await p.text('Download of Minecraft');
  await p.shot('02-create', { full: true });
  // On changing type it does not ask about a version only the other one has.
  await p.js(`[...document.querySelectorAll('.create label')].find(l => l.innerText.startsWith('Forge')).click()`);
  await p.text('Download of Forge');
  await p.click('Vanilla');
  await p.text('Download of Minecraft');
  const trouble = await p.js(`document.querySelector('.toast')?.innerText ?? document.querySelector('main').innerText.match(/.*Reintentar/)?.[0]`);
  ok(!trouble, 'changing the type gives no errors: ' + trouble);
  // The terms are read in the browser, also with the wheel, and reading them is not accepting them.
  const link = 'css:.summary a.link', terms = 'https://aka.ms/MinecraftEULA';
  await p.click(link);
  ok(opened(p) === terms, 'the link goes through the made-up browser: ' + opened(p));
  rmSync(join(p.dir, 'browser.txt'));
  await p.wait(1000);
  await p.press(link, 'middle');
  ok(opened(p) === terms, 'the same with the wheel: ' + opened(p));
  ok(!(await p.js(`document.querySelector('.summary input[type=checkbox]').checked`)), 'reading them does not accept them');
  await p.type('css:#name', 'Friday world');
  await p.click('css:.create [data-flame=alma] input');
  await p.shot('03-create-name');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.text('Installing');
  await p.wait(350);
  await p.shot('04-installing');
  await p.click('Servers');
  await p.wait(200);
  ok(await p.js(`document.querySelectorAll('.tile .track').length`) === 1, 'the home page shows how far it is');
  await p.shot('05-home-installing');
  await p.click('css:.tile-open');
  await isOff(p, 'installed');
  await p.wait(300);
  await p.shot('06-off');
});
