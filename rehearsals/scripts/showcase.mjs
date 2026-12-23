// The screenshots to show off bonfire, at double size. The servers, the players and the mod store
// are made up.
import { run } from '../remote.mjs';
import { make, turnOn, joinGame, addressOf } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  const quiet = async () => {
    await p.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 700, y: 5 });
    await p.js('document.activeElement.blur()');
    await p.wait(350);
  };
  const big = async name => {
    await p.resize(1180, 740, 2);
    await quiet();
    await p.shot(name);
    await p.resize(1180, 740);
  };
  const style = async (name, look, group) => {
    await p.click('Servers');
    await p.click('Options for ' + name);
    await p.click('Name, look and group…');
    await p.wait(300);
    await p.click(`css:.looks label:nth-child(${look})`);
    await p.type('css:#group', group);
    await p.click('Save');
    await p.until(`!document.querySelector('.dialog')`, 'saved');
  };
  await make(p, 'Friday world', { flame: 'alma', land: 'nieve' });
  await make(p, 'Ore and steam', { flame: 'lavanda', land: 'cueva', kind: 'Fabric', version: '26.3' });
  await p.click('Mods');
  for (const name of ['Create', 'Lithium', 'Sodium']) {
    if (name !== 'Create') await p.click('Add');
    await p.type('css:#search', name);
    await p.until(`document.querySelectorAll('.hit').length === 1 && document.querySelector('.hit').innerText.includes('${name}')`, name);
    await p.click('css:.hit');
    await p.until(`!document.querySelector('.dialog .btn-main').disabled`, 'it can be added');
    await p.wait(250);
    if (name === 'Create') await big('150-sheet');
    await p.click('css:.dialog .btn-main');
    await p.until(`!document.querySelector('.dialog')`, name + ' added');
  }
  await p.click('Installed');
  await big('151-mods');
  await make(p, 'Nico tests', { flame: 'sol', land: 'desierto' });
  await style('Friday world', 4, 'With the usual crowd');
  await style('Ore and steam', 13, 'With the usual crowd');
  await p.click('Friday world');
  await turnOn(p);
  const friends = ['Marta', 'Nico'];
  for (const name of friends) {
    await p.type('css:#invite', name);
    await p.click('Invite');
    await p.until(`document.querySelector('#invite').value === ''`, 'invited');
  }
  const address = await addressOf(p), people = [await joinGame(address, 'Steve')];
  for (const [i, name] of friends.entries()) people.push(await joinGame(address, name, `127.77.0.${i + 1}`));
  await p.text('Steve');
  await p.click('css:.person[aria-expanded="true"]');
  // Nobody comes through a tunnel here. Friends who do are in color.
  await p.js(`document.querySelectorAll('.person').forEach(e => e.removeAttribute('data-away'))`);
  await p.wait(900);
  await big('152-playing');
  await p.click('Servers');
  await p.wait(300);
  await big('153-servers');
  people.forEach(s => s.destroy());
  await p.click('Join with a code');
  await big('154-enter');
  ok(true, 'screenshots');
});
