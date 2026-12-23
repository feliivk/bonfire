// "Play": the launcher opens straight into the server. If it is not clear which one to use, it is
// chosen once.
import { copyFileSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { isOff, make, turnOn, joinGame, tell, addressOf } from '../steps.mjs';
import { checkWidths } from '../review.mjs';

const button = `document.querySelector('.camp-head .row .btn')`;
const idle = p => p.until(`${button}?.innerText.trim() === 'Play'`, 'the button is “Play” again', 16000);
const names = `[...document.querySelectorAll('.dialog .hit strong')].map(e => e.innerText).join()`;

/** A Prism Launcher instance without mods. */
function instance(p, folder, version) {
  const dir = join(p.dir, 'pc/instances', folder);
  mkdirSync(join(dir, 'minecraft'), { recursive: true });
  writeFileSync(join(dir, 'mmc-pack.json'), JSON.stringify({ formatVersion: 1, components: [{ uid: 'net.minecraft', version }] }));
  writeFileSync(join(dir, 'instance.cfg'), `[General]\nname=${folder}\n`);
}

/** What the launcher was asked for. Nothing, if it was not opened. */
async function requested(p, ms = 5000) {
  const file = join(p.dir, 'pc/opened.txt');
  for (let i = 0; i < ms / 50; i++) {
    const said = existsSync(file) ? readFileSync(file, 'utf8') : '';
    if (said.endsWith('.')) { rmSync(file); return said.slice(0, -1); }
    await p.wait(50);
  }
}

await run({ env: { REHEARSAL_PC: '1' } }, async (p, ok) => {
  const look = checkWidths(p, ok);
  await p.resize(1180, 740);
  await make(p, 'Friday night');
  ok(!await p.js(`!!${button} && ${button}.innerText.includes('Play')`), 'while off, playing is not offered');
  await turnOn(p);
  const address = await addressOf(p);
  const oranges = () => p.js(`[...document.querySelectorAll('.stage .btn-main')].filter(e => e.getClientRects().length).map(e => e.innerText.trim()).join()`);
  ok(await oranges() === 'Invite', 'without friends, inviting comes first');

  // No instance is of this version: a launcher is chosen, and it just opens.
  await p.click('Play');
  await p.text('What do you want to play with?');
  await p.until(`${names} === 'Prism Launcher,Modrinth App'`, 'the launchers of the PC');
  await p.wait(300);
  await p.shot('190-play-launchers');
  await look('play-launchers', [320, 414]);
  await p.click('css:.dialog .hit');
  await p.text('In Multiplayer, “Friday night” shows up by itself.');
  ok(existsSync(join(p.dir, 'pc/arguments.txt')) && await requested(p, 300) === undefined, 'the launcher opens, with nothing else');
  ok(await p.js(`${button}.innerText.includes('Opening')`), 'the button says that it is opening');
  await p.shot('191-play-opening');

  // When one that works appears, it goes straight in without asking.
  instance(p, 'No mods', '26.3');
  await idle(p);
  await p.click('Play');
  ok(await requested(p) === `--launch|No mods|--server|${address}`, 'opens the instance inside the server');
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'and asks nothing');

  // To use another, the menu.
  instance(p, 'With friends', '26.3');
  await p.click('css:.camp-head .btn-icon');
  await p.click('Choose what to play with…');
  await p.until(`${names} === 'No mods,With friends,Prism Launcher,Modrinth App'`, 'the two instances');
  await p.wait(300);
  await p.shot('192-play-choose');
  await look('play-choose', [320]);
  await p.click('With friends');
  ok(await requested(p) === `--launch|With friends|--server|${address}`, 'opens the chosen one');
  await p.until(`!document.querySelector('dialog[open]')`, 'the window closes');
  await look('play-opening', [320]);
  await p.click('Console');
  await look('play-console', [320]);
  await p.click('Friends');

  // With a friend invited, the first thing is to send them the code; then, play.
  await p.type('css:#invite', 'Marta');
  await p.click('Invite');
  await p.text('juego-');
  ok(await oranges() === 'Copy message', 'first, sending the code: ' + await oranges());
  await p.click('Marta');
  await p.wait(200);
  ok(await oranges() === 'Opening', 'with the sheet closed, playing: ' + await oranges());
  const me = await joinGame(address, 'Berta');
  await p.text('Berta is playing');
  me.destroy();
  await p.gone('Berta is playing');
  await p.click('Turn off');
  await isOff(p);
});

// With a modpack, the instance has to have the same mods.
await run({ name: 'play-mods', env: { REHEARSAL_PC: '1' } }, async (p, ok) => {
  const mods = join(p.dir, 'pc/instances/Cursed Walking/minecraft/mods');
  // The one that is on no page is added by hand in both places.
  copyFileSync(join(p.dir, 'pc/Servers/cursed-walking/mods/own.jar'), join(mods, 'own.jar'));
  await p.resize(1180, 740);
  await p.click('Create server');
  await p.click('Import');
  await p.click('css:.hit');
  await p.text('A copy is made');
  await p.click('css:.summary .btn-main');
  await isOff(p, 'imported');
  await turnOn(p);
  const address = await addressOf(p);
  await p.click('Play');
  ok(await requested(p) === `--launch|Cursed Walking|--server|${address}`, 'with the same mods it does not ask');

  // If one changes version, a warning comes before opening it.
  renameSync(join(mods, 'jei-1.0.jar'), join(mods, 'jei-0.9.jar'));
  await p.click('css:.camp-head .btn-icon');
  await p.click('Choose what to play with…');
  await p.text('It\'s missing a mod');
  await p.wait(300);
  await p.shot('193-play-modpack');
  await checkWidths(p, ok)('play-modpack', [320, 768]);
  await p.click('Cursed Walking');
  ok(await requested(p) === `--launch|Cursed Walking|--server|${address}`, 'it can be opened even if one is missing');
});

// A friend's server opens the same way, with the address it has on this PC.
await run({ name: 'play-friend', env: { REHEARSAL_PC: '1', REHEARSAL_FRIEND: '27421' } }, async (p, ok) => {
  await p.resize(1180, 740);
  instance(p, 'With friends', '26.3');
  await p.text('Isle of Marta');
  await p.click('css:.tile-open');
  tell(p, 'friend.txt', 'turn on');
  await p.until(`document.querySelector('.camp').dataset.light === 'high' && ${button}?.innerText.trim() === 'Play'`, 'it can be played', 20000);
  ok(await p.js(`[...document.querySelectorAll('.stage .btn-main')].length`) === 1, 'only one orange button');
  await p.shot('194-play-friend');
  await checkWidths(p, ok)('play-friend', [320, 414, 768]);
  const address = await addressOf(p);
  await p.click('Play');
  ok(await requested(p) === `--launch|With friends|--server|${address}`, 'opens their server');

  // If theirs has mods, they have to be installed first: the launcher receives the pack.
  tell(p, 'friend.txt', 'mods');
  await p.text('install the same mods');
  await p.click('css:.camp-head .btn-icon');
  await p.click('Choose what to play with…');
  await p.text('No Minecraft on this PC has the server\'s mods.');
  await p.wait(300);
  await p.shot('195-play-without-mods');
  await checkWidths(p, ok)('play-without-mods', [320]);
  await p.key('Escape', 'Escape', 27);
  await p.gone('What do you want to play with?');
  await p.click('Prepare for my launcher');
  await p.text('Ready for your launcher');
  await p.wait(300);
  await p.shot('196-package-launcher');
  await checkWidths(p, ok)('package-launcher', [320, 414]);
  await p.click('Open in Prism Launcher');
  ok(await requested(p) === `--import|${join(p.dir, 'bonfire/paquetes/Isle of Marta.mrpack')}`, 'Prism gets the package');
});
