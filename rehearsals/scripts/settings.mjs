// The game rules, the name, the schedule, the templates, restarting and deleting.
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { turnOff, make, turnOn } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await make(p, 'Island of Ñandú', { flame: 'musgo' });
  const files = join(p.dir, 'bonfire', 'servidores', 'island-of-nandu');
  const record = () => JSON.parse(readFileSync(join(files, 'bonfire.json'), 'utf8'));
  await p.click('Settings');
  const sections = await p.js(`[...document.querySelectorAll('.sections button')].map(b => b.innerText)`);
  console.log('groups:', sections.join(', '));
  const go = async name => { await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`); await p.wait(120); };
  for (const [i, name] of sections.entries()) {
    await go(name);
    await p.wait(name === 'General' ? 400 : 50);
    await p.shot(`70-settings-${i + 1}`, { full: true });
  }

  // A switch is saved as it is touched.
  await go(sections[0]);
  await p.click('css:.settings .switch');
  await p.wait(200);
  ok(Object.keys(record().settings).length > 0, 'the setting is saved');

  // The name, with Enter. Empty is not accepted and what was there comes back.
  await go('General');
  await p.type('css:.settings .input', 'New island');
  await p.key('Enter', 'Enter', 13);
  await p.until(`document.querySelector('h1').innerText === 'New island'`, 'new name');
  ok(record().name === 'New island', 'the name is saved');
  await p.type('css:.settings .input', '');
  await p.key('Enter', 'Enter', 13);
  await p.wait(250);
  ok(await p.js(`document.querySelector('.settings .input').value`) === 'New island', 'an empty name is undone');

  await go('Schedule');
  await p.click('css:.settings .switch');
  await p.text('Next:');
  await p.click('css:.days label:nth-child(1) input');
  await p.wait(200);
  await p.shot('71-schedule');
  ok(record().schedule?.days?.[0] === false && record().schedule.days[1] === true, 'the days are saved');
  // If it cannot be saved, the day and the time stay as they really are.
  const hour = `document.querySelector('#schedule-on')`, day = n => `document.querySelector('.days label:nth-child(${n}) input').checked`;
  mkdirSync(join(files, 'bonfire.json.tmp'));
  await p.click('css:.days label:nth-child(2) input');
  await p.text('Couldn\'t save');
  await p.wait(150);
  ok(await p.js(day(2)), 'the day does not change if it was not saved');
  await p.js(`(e => { e.value = '07:30'; e.dispatchEvent(new Event('change', { bubbles: true })); })(${hour})`);
  await p.until(`${hour}.value === '18:00'`, 'nor the hour');
  while (await p.js(`!!document.querySelector('.toast')`)) await p.click('css:.toast button');
  rmSync(join(files, 'bonfire.json.tmp'), { recursive: true });
  await p.click('css:.days label:nth-child(2) input');
  await p.until(`!${day(2)}`, 'and afterwards it does');
  await p.click('css:.days label:nth-child(2) input');
  await p.wait(150);
  ok(record().schedule.days[1] === true, 'it stays as it was');
  // An erased time is not valid: the one that was there comes back.
  await p.js(`(e => { e.value = ''; e.dispatchEvent(new Event('change', { bubbles: true })); })(${hour})`);
  await p.until(`${hour}.value === '18:00'`, 'the previous hour comes back');
  // On removing it and setting it again, it is still the same one.
  await p.click('css:.settings .switch');
  await p.until(`!document.querySelector('.days')`, 'no schedule');
  await p.click('css:.settings .switch');
  await p.until(`document.querySelector('.days label:nth-child(1) input')?.checked === false`, 'with the same days');

  await go('Folder and more');
  await p.type('css:#template', 'Ours');
  await p.click('Save');
  await p.wait(250);
  ok(await p.js(`document.querySelector('#template').placeholder`) === 'Saved', 'the template was saved');
  // With the same name the first would be lost, so it asks.
  await p.type('css:#template', 'ours');
  await p.click('Save');
  await p.text('Replace “Ours” with this one?');
  await p.wait(300);
  await p.shot('71b-another-template');
  await p.click('Replace it');
  await p.gone('Replace “Ours” with this one?');
  await p.until(`document.querySelector('#template').value === ''`, 'the new one stays');

  // A damaged program is downloaded again, and nothing else is touched.
  const program = join(files, 'servidor', 'server.jar');
  const whole = readFileSync(program);
  writeFileSync(program, 'half done');
  await p.click('Download it again');
  await p.until(`!document.querySelector('.settings [aria-busy=true]')`, 'downloaded');
  ok(readFileSync(program).equals(whole), 'the program is whole again');

  // While on, a rule applies on the spot and the rest asks for a restart.
  await turnOn(p);
  await go(sections[0]);
  await p.click('css:.settings .switch');
  await p.wait(300);
  ok(!(await p.js(`!!document.querySelector('.notice')`)), 'a rule applies without restarting');
  await go('Server');
  await p.click('css:.settings .stepper .btn:last-of-type');
  await p.text('Some changes apply after a restart');
  // Typing a number takes nobody out of the field.
  const number = `document.querySelector('.settings .stepper input')`;
  const more = 1 + +await p.js(`${number}.value`);
  await p.type('css:.settings .stepper input', String(more));
  await p.key('Enter', 'Enter', 13);
  await p.wait(250);
  ok(await p.js(`document.activeElement === ${number} && ${number}.value === '${more}'`), 'the field is still selected');
  await p.shot('72-asks-restart');
  await p.click('Restart');
  await p.gone('Some changes apply after a restart');
  await p.until(`document.querySelector('.camp').dataset.light === 'high'`, 'on again');
  await p.wait(550);
  await turnOff(p);

  // The new template shows up when creating another.
  await p.click('Create server');
  await p.text('ours');
  await p.click('New island');
  await p.click('Settings');
  await go('Folder and more');
  await p.click('css:.settings .btn-danger');
  await p.text('Delete “New island”?');
  await p.wait(350);
  await p.shot('73-delete');
  await p.click('Cancel');
  await p.gone('Delete “New island”?');
  await p.click('css:.settings .btn-danger');
  await p.click('css:.dialog .btn-danger');
  await p.until(`!document.querySelector('.camp-name .status') || !document.body.innerText.includes('New island')`, 'deleted');
  ok(!existsSync(join(files, 'bonfire.json')), 'it is gone');
});
