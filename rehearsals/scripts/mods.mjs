// Mods from several sites: search, read the card, add, sort and remove.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { checkWidths } from '../review.mjs';
import { turnOff, arrive, make, pick, turnOn, opened, state } from '../steps.mjs';

const rows = `[...document.querySelectorAll('.mods tbody tr')].map(r => r.querySelector('strong').innerText).join(', ')`;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'With mods', { flame: 'alma', kind: 'Fabric', version: '26.3' });
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.hit').length > 0`, 'results');
  await p.wait(400);
  await p.shot('60-search-mods', { full: true });
  // The order is asked of the site: the made-up one gives the recently published reversed.
  const hits = `[...document.querySelectorAll('button.hit strong')].map(e => e.innerText).join()`;
  const usual = await p.js(hits);
  await p.choose('[aria-label=Sort]', 'published');
  await p.until(`${hits} === '${usual.split(',').reverse().join()}'`, 'the new first');
  await p.choose('[aria-label=Sort]', 'relevance');
  await p.until(`${hits} === '${usual}'`, 'as it was');

  // The card: what it is, which version, and adding it.
  await p.click('css:.hit');
  await p.until(`document.querySelector('#mod-version')?.value`, 'versions');
  await p.until(`!document.querySelector('.prose').innerText.includes('Reading')`, 'description');
  await p.wait(350);
  await p.shot('61-sheet');
  const first = await p.js(`document.querySelector('.dialog h2').innerText`);
  await p.click('css:.dialog .btn-main');
  await p.until(`!document.querySelector('.dialog') && document.querySelector('.hit').innerText.includes('Added')`, 'added');
  await p.wait(200);
  await p.shot('62-added');

  // CurseForge opens in the browser, with what was typed and the Minecraft set.
  await p.type('css:#search', 'just enough');
  await p.click('Search on CurseForge');
  await p.wait(200);
  ok(/version=26\.3&.*search=just(%20|\+)enough/.test(opened(p)), 'opens the search: ' + opened(p));
  // What gets downloaded shows up to be added.
  arrive(p, 'jei-1.0.jar');
  await p.text('Just downloaded');
  await p.wait(300);
  await p.shot('63-just-downloaded', { full: true });
  ok(await p.js(`document.querySelectorAll('main div.hit').length`) === 1, 'only one');
  await p.click('css:div.hit .btn');
  await p.gone('Just downloaded');
  await p.type('css:#search', 'zzzz');
  await p.text('None match');
  await p.shot('64-no-results');
  await p.type('css:#search', 'sodium');
  await p.until(`document.querySelectorAll('.hit').length === 1`, 'only that one');
  await p.click('css:.hit');
  await p.until(`!document.querySelector('.dialog .btn-main').disabled`, 'it can be added');
  await p.click('css:.dialog .btn-main');
  await p.until(`!document.querySelector('.dialog')`, 'added');

  // The list.
  await p.click('Installed');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 3`, 'the list');
  await p.wait(300);
  await p.shot('65-installed');
  // Whoever has it also plays.
  await p.click('Prepare for my launcher');
  await p.text('Ready for your launcher');
  await p.wait(350);
  await p.shot('65b-package');
  await p.key('Escape', 'Escape', 27);
  await p.gone('Ready for your launcher');
  const names = await p.js(rows);
  console.log('installed:', names);
  ok(names === names.split(', ').sort((a, b) => a.localeCompare(b)).join(', '), 'they go by name');
  await p.click('Last modified');
  await p.wait(150);
  ok(await p.js(`document.querySelector('th.mod-date').getAttribute('aria-sort')`) === 'descending', 'sorted by date');
  await p.type('css:#filter', 'sod');
  ok((await p.js(rows)).split(', ').length === 1, 'the filter leaves one: ' + await p.js(rows));
  await p.type('css:#filter', '');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 3`, 'the three come back');
  await p.click('css:.mods .switch');
  await p.until(`!!document.querySelector('.mods tr[data-off]')`, 'one off');
  await p.shot('66-one-off');
  await p.click('css:.mods tr[data-off] .switch');
  await p.until(`!document.querySelector('.mods tr[data-off]')`, 'on again');

  // A new version downloaded by hand takes the place of the old one.
  arrive(p, 'jei-2.0.jar');
  await p.text('Update', 5000);
  await p.wait(300);
  await p.shot('66b-new-version-downloaded');
  await p.click('Update');
  await p.gone('Just downloaded');
  ok(await p.js(`[...document.querySelectorAll('.mods tbody tr')].find(r => r.innerText.includes('Just Enough')).querySelector('.mod-version').innerText`) === '2.0', 'the new one stays');
  ok(await p.js(`document.querySelectorAll('.mods tbody tr').length`) === 3, 'and not both');

  // Changing version, and removing.
  await p.click(first);
  await p.until(`document.querySelector('#mod-version')?.value`, 'versions');
  await p.wait(350);
  await p.shot('67-installed-sheet');
  const other = await p.js(`[...document.querySelectorAll('#mod-version option')].map(o => o.value).find(v => v !== document.querySelector('#mod-version').value) ?? ''`);
  if (other) {
    await p.choose('#mod-version', other);
    await p.click('Change version');
    await p.until(`!document.querySelector('.dialog')`, 'changed');
    await p.click(first);
    await p.until(`document.querySelector('#mod-version')?.value === '${other}'`, 'the chosen one stays');
  }
  console.log('another version:', other || 'there is none');
  const many = (await p.js(rows)).split(', ').length;
  await p.click('Remove');
  await p.until(`!document.querySelector('.dialog') && document.querySelectorAll('.mods tbody tr').length === ${many - 1}`, 'removed');

  // A mod does not let it turn on: it says which, and it turns on without it.
  const failure = join(p.dir, 'bonfire', 'servidores', 'with-mods', 'servidor', 'fail.txt');
  const notice = `document.querySelector('.notice[data-bad]').innerText`;
  const broken = async (lines) => {
    writeFileSync(failure, lines.join('\n'));
    await p.wait(550);
    await p.click('css:.camp-head .btn-main');
    await p.until(`${state} === 'Crashed'`, 'crashed', 20000);
    await p.wait(200);
  };
  await broken([
    'with jei-2.0.jar',
    '[05:28:24] [main/ERROR] [minecraft/Main]: Failed to start the minecraft server',
    'net.minecraftforge.fml.LoadingFailedException: Loading errors encountered: [',
    '\tJust Enough Items (jei) has failed to load correctly',
    ']',
    '\tat net.minecraft.server.Main.main(Main.java:125)',
  ]);
  ok((await p.js(notice)).includes('It seems to be because of Just Enough Items (JEI).'), 'says which: ' + await p.js(notice));
  await p.shot('69-a-mod-fails');
  await checkWidths(p, ok)('a mod fails', [320, 414, 768]);
  await p.click('Turn on without it');
  await p.until(`${state} === 'On, nobody playing'`, 'on without it', 20000);
  ok(await p.js(`document.querySelectorAll('.mods tr[data-off]').length`) === 1, 'it stays off in the list');
  await p.wait(550);
  await turnOff(p);

  // Another asks for it and it is off: it turns on with it.
  await broken(['without jei-2.0.jar', "\tMod ID: 'jei', Requested by: 'lithium', Expected range: '[1,)', Actual version: '[MISSING]'"]);
  ok((await p.js(notice)).startsWith('Just Enough Items (JEI) is off'), 'says that it is off: ' + await p.js(notice));
  await p.shot('69b-a-mod-off');
  await p.click('Turn on with it');
  await p.until(`${state} === 'On, nobody playing'`, 'on with it', 20000);
  await p.wait(550);
  await turnOff(p);

  // And if it is not there, it takes you to search for it.
  await p.click('Backups');
  await broken(['without nothing.jar', "\t - Mod 'Lithium' (lithium) 1.0 requires any version of fabric-api, which is missing!"]);
  ok((await p.js(notice)).startsWith('fabric-api is missing'), 'says which one is missing');
  await p.shot('69c-a-mod-missing');
  await p.click('Find it');
  await p.until(`!!document.querySelector('.mods')`, 'in Mods');
  rmSync(failure);
  await p.wait(550);

  // One that is removed and comes back does not open its sheet by itself.
  const jei = 'Just Enough Items', total = await p.js(`document.querySelectorAll('.mods tbody tr').length`);
  await p.click(jei);
  await p.click('Remove');
  await p.until(`!document.querySelector('.dialog') && document.querySelectorAll('.mods tbody tr').length === ${total - 1}`, 'removed');
  pick(p, join(p.dir, 'Downloads', 'jei-2.0.jar'));
  await p.click('From a file');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === ${total}`, 'added again');
  await p.wait(300);
  ok(!await p.js(`!!document.querySelector('.dialog')`), 'its sheet stays closed');

  // While on they are not touched.
  await turnOn(p);
  await p.text('To change them, turn off the server first.');
  ok(await p.js(`[...document.querySelectorAll('.mods .switch')].every(s => s.disabled)`), 'on, they are not touched');
  await p.shot('68-on');
  await turnOff(p);

  // Without a mod it had, the world is saved first. If it cannot be, the player decides.
  const copies = join(p.dir, 'bonfire', 'copias', 'with-mods');
  rmSync(copies, { recursive: true, force: true });
  mkdirSync(join(copies, '..'), { recursive: true });
  writeFileSync(copies, 'a folder does not fit here');
  await p.click(jei);
  await p.click('Remove');
  await p.until(`!document.querySelector('.dialog') && document.querySelectorAll('.mods tbody tr').length === ${total - 1}`, 'removed');
  await p.click('css:.camp-head .btn-main');
  await p.until(`${state} === 'Crashed'`, 'it does not open it', 20000);
  await p.wait(200);
  ok((await p.js(notice)).startsWith('Couldn\'t save the world before opening it'), 'says why: ' + await p.js(notice));
  ok(await p.js(`document.querySelectorAll('.toast').length`) === 0, 'and does not tell it twice');
  await p.shot('69d-no-backup');
  await checkWidths(p, ok)('no backup', [320, 768]);
  await p.click('Turn on without a backup');
  await p.text('Turn on without a backup?');
  await p.wait(350);
  await p.shot('69e-turn-on-without-backup');
  await p.click('Cancel');
  await p.gone('Turn on without a backup?');
  ok(await p.js(state) === 'Crashed', 'cancelling does not open it');
  await p.click('Turn on without a backup');
  await p.text('Turn on without a backup?');
  await p.click('css:.dialog .btn-danger');
  await p.until(`${state} === 'On, nobody playing'`, 'on', 20000);
  await p.wait(550);
  await turnOff(p);
});
