// That the program replaces itself with a newer one and opens again.
import { createHash, createPrivateKey } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { out, program, run, target } from '../remote.mjs';
import { make, turnOn, opened, state } from '../steps.mjs';
import { changes } from '../../tools/changes.mjs';
import { seal } from '../../tools/sign.mjs';

// 32 times the 7. Only the rehearsal accepts it.
const key = createPrivateKey({ key: Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), Buffer.alloc(32, 7)]), format: 'der', type: 'pkcs8' });

// A folder like the one someone would have: the program and, next to it, the new version.
const home = join(out, 'update-app-program'), exe = join(home, 'bonfire.exe');
rmSync(home, { recursive: true, force: true });
mkdirSync(join(home, 'examples'), { recursive: true });
copyFileSync(program, exe);
copyFileSync(join(target, 'debug', 'examples', 'fake.exe'), join(home, 'examples', 'fake.exe'));
const mark = Buffer.from('the new one'), fresh = Buffer.concat([readFileSync(program), mark]);
// With what is really said, it shows whether it fits.
const notes = changes('docs/changelog.es.md')[0].lines, notes_en = changes('CHANGELOG.md')[0].lines;
const notice = (extra = {}, after = {}) => writeFileSync(join(home, 'novedades.json'), JSON.stringify({ ...seal({
  version: '9.9.9', notes, notes_en, file: 'bonfire-9.9.9.exe', size: fresh.length,
  sha256: createHash('sha256').update(fresh).digest('hex'), ...extra,
}, key), ...after }));
const isNew = () => readFileSync(exe).subarray(-mark.length).equals(mark);

try {
  await run({ exe }, async (p, ok) => {
    await p.resize(1180, 740);
    await p.click('css:.brand');
    await p.text('There is no newer version');
    await p.wait(350);
    await p.shot('140-up-to-date');
    await p.click('See the code');
    ok(opened(p) === 'https://github.com/feliivk/bonfire', 'goes to the code: ' + opened(p));
    ok(await p.js(`!document.querySelector('.dialog pre')`), 'the licenses are not loaded until they are asked for');
    const clock = Date.now();
    await p.click('Licenses of fonts, icons and libraries');
    await p.until(`document.querySelector('.dialog pre')?.innerText.includes('Rust libraries')`, 'the licenses');
    console.log('the licenses take', Date.now() - clock, 'ms');
    await p.wait(200);
    await p.shot('140-licenses');
    await p.click('Licenses of fonts, icons and libraries');

    // One that someone changed after signing it is not even shown.
    writeFileSync(join(home, 'bonfire-9.9.9.exe'), fresh);
    notice({}, { notes: ['Download it from somewhere else.'], notes_en: ['Download it from somewhere else.'] });
    await p.click('Check again');
    await p.text('There is no newer version');
    await p.wait(350);
    ok(!await p.js(`document.body.innerText.includes('9.9.9')`), 'without a good signature, there is no news');

    // A damaged new version touches nothing.
    notice({ sha256: '0'.repeat(64) });
    await p.click('Check again');
    await p.text('Version 9.9.9 is here');
    await p.wait(200);
    await p.shot('141-new-version');
    await p.resize(320, 640);
    await p.wait(300);
    await p.shot('141-new-version-320');
    await p.resize(1180, 740);
    await p.wait(300);
    ok(await p.js(`document.querySelector('.dialog').getBoundingClientRect().bottom - document.querySelector('.dialog .btn-main').getBoundingClientRect().bottom`) >= 16, 'the button is seen whole and without touching the edge');
    ok(await p.js(`(d => d.scrollHeight <= d.clientHeight)(document.querySelector('.dialog'))`), 'only the list of changes scrolls');
    await p.key('Escape', 'Escape', 27);
    await p.until(`!document.querySelector('.dialog')`, 'closed');
    await p.click('Update to 9.9.9');
    await p.until(`document.activeElement.innerText === 'Update'`, 'on opening it, the focus is on Update');
    await p.click('css:.dialog .btn-main');
    await p.text('is damaged');
    ok(!isNew(), 'damaged, it is not changed');
    await p.wait(200);
    await p.shot('142-damaged');
    const seen = `(() => { const toast = document.querySelector('.dialog .toast'), box = toast.getBoundingClientRect();
      return toast.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2)); })()`;
    ok(await p.js(seen), 'the notice is seen above the dialog');
    await p.click('css:.dialog .toast .btn');
    await p.gone('is damaged');
    ok(await p.js(`document.querySelector('.dialog').open`), 'closing the notice does not close the dialog');
    await p.key('Escape', 'Escape', 27);

    // It arrives fine, but Windows does not allow opening it: the previous one comes back.
    const before = readFileSync(exe), odd = Buffer.from('this is not a program');
    writeFileSync(join(home, 'bonfire-9.9.8.exe'), odd);
    notice({ version: '9.9.8', file: 'bonfire-9.9.8.exe', size: odd.length, sha256: createHash('sha256').update(odd).digest('hex') });
    await p.click('css:.brand');
    await p.text('Version 9.9.8 is here');
    await p.click('css:.dialog .btn-main');
    await p.follow();
    await p.text('Servers');
    await p.resize(1180, 740);
    ok(readFileSync(exe).equals(before), 'if the new one does not open, the previous one comes back');
    ok(p.log().includes('so the one you had comes back'), 'and tells about it');
    await p.wait(300);
    ok(!existsSync(exe + '.viejo') && !existsSync(exe + '.nuevo'), 'no leftovers next to it');
    notice();

    // With a server on, it is saved and turned off first.
    await make(p, 'Still here', { flame: 'alma' });
    await turnOn(p);
    await p.click('css:.brand');
    await p.text('Version 9.9.9 is here');
    await p.wait(1200); // reads the notice again
    await p.shot('143-with-one-on');
    ok(await p.js(`document.querySelector('.dialog').innerText.includes('turns off Still here')`), 'and it says so first');
    await p.js(`document.querySelector('.dialog .btn-main').click()`);
    await p.follow();
    await p.text('Servers');
    await p.resize(1180, 740);
    ok(isNew(), 'now it is the new one');
    await p.wait(1500);
    ok(!existsSync(exe + '.viejo') && !existsSync(exe + '.nuevo'), 'the previous one is gone');
    await p.click('Still here');
    ok(await p.js(state) === 'Off', 'its servers are still there: ' + await p.js(state));
    ok(readFileSync(join(p.dir, 'bonfire', 'servidores', 'still-here', 'servidor', 'orders.txt'), 'utf8').includes('stop'), 'it was turned off properly');
  });
} finally {
  // The one that opened by itself is not a child of this script: it is closed by its path.
  const mine = `Get-CimInstance Win32_Process -Filter "Name='bonfire.exe'" | Where-Object { $_.ExecutablePath -eq '${exe}' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }`;
  execFileSync('powershell', ['-NoProfile', '-Command', mine], { stdio: 'ignore' });
}
