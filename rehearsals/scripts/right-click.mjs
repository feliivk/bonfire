// The right button: copy and paste where useful, and never a web page's menu.
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { make, turnOn } from '../steps.mjs';

const EDITS = 'undo redo - cut copy paste selectAll';

await run({}, async (p, ok) => {
  const told = join(p.dir, 'menu.txt');
  const offered = async doing => {
    rmSync(told, { force: true });
    await doing();
    await p.wait(200);
    return existsSync(told) ? readFileSync(told, 'utf8') : '';
  };
  const over = q => offered(() => p.right(q));
  const chosen = () => p.js('String(getSelection()).trim()');
  const says = async (q, menu, what) => { const m = await over(q); ok(m === menu, `${what}: “${m}”`); };

  await p.resize(1180, 740);
  await p.click('Create server');
  await p.text('Download of');
  await says('css:#name', EDITS, 'where one types, cut and paste');
  await says('css:a.link', '', 'on a link, nothing');
  await says('css:h1', '', 'on a title, nothing');
  await p.click('css:.brand');
  await p.key('Escape', 'Escape', 27);

  await make(p, 'Friday world');
  await says('css:.address', 'copy', 'on the address, copy');
  ok(await chosen() === await p.js(`document.querySelector('.address').innerText`), 'and it is selected whole: ' + await chosen());
  await p.click('Console');
  await p.text('What the server says shows up here');
  await says('css:.order input', '', 'with the commands off, nothing');
  await says('css:.log', '', 'with the console empty, nothing');

  await turnOn(p);
  await p.click('Console');
  await p.text('For help, type');
  const line = n => `.log [data-level]:nth-child(${n})`;
  await says(`css:${line(2)} span`, 'copy', 'on a line of the console, copy');
  ok(await chosen() === await p.js(`document.querySelector('${line(2)} span').innerText`), 'the line without the time: ' + await chosen());
  // The time is painted by the style: it cannot be targeted by its name.
  const left = await p.js(`(r => ({ x: r.x + 12, y: r.y + r.height / 2 }))(document.querySelector('${line(3)}').getBoundingClientRect())`);
  const time = await offered(async () => {
    for (const type of ['mousePressed', 'mouseReleased']) await p.send('Input.dispatchMouseEvent', { type, ...left, button: 'right', clickCount: 1 });
  });
  ok(time === 'copy' && await chosen() === await p.js(`document.querySelector('${line(3)} span').innerText`), `and on its time too: “${time}”`);
  // What was already selected underneath is not touched.
  await p.js(`(e => getSelection().setBaseAndExtent(document.querySelector('${line(1)} span'), 0, e, e.childNodes.length))(document.querySelector('${line(3)} span'))`);
  await says(`css:${line(2)} span`, 'copy', 'with several lines selected, copy');
  ok((await chosen()).split('\n').length === 3, 'the three are still selected, without blank lines in between');
  await p.shot('230-console-chosen');
  await says('css:.order input', EDITS, 'on, in the commands it can be pasted');
  await says('css:.order button', '', 'on a button, nothing');

  // On the home page bonfire's menu comes up, and only that one.
  await p.click('Servers');
  await says('css:.tile', '', 'on a server, nothing from the browser');
  ok(await p.js(`document.querySelectorAll('.menu [role=menuitem]').length`) > 3, 'and the menu of bonfire, yes');
});
