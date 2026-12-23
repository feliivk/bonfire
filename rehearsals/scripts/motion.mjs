// The fire and the snow move, use little and stay still if Windows asks; and each drawing pixel
// takes up whole screen pixels.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { make, turnOn, joinGame, addressOf } from '../steps.mjs';

await run({}, async (p, ok) => {
  const motion = value => p.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value }] });
  await motion('no-preference');
  await p.resize(1180, 740);
  await make(p, 'With embers', { land: 'nieve' });
  await turnOn(p);
  const friend = await joinGame(await addressOf(p), 'Marta');
  await p.text('Marta');
  await p.wait(1200);
  const frame = () => p.js(`getComputedStyle(document.querySelector('.fire div')).transform`);
  const flake = () => p.js(`new DOMMatrix(getComputedStyle(document.querySelector('.camp-air')).transform).m42 / 3`);
  const seen = new Set(), falls = new Set();
  for (let i = 0; i < 12; i++) { seen.add(await frame()); falls.add(await flake()); await p.wait(70); }
  ok(seen.size >= 5, 'the fire moves: ' + [...seen].join(' '));
  ok(falls.size >= 3 && [...falls].every(Number.isInteger), 'the snow falls pixel by pixel: ' + [...falls].join(' '));
  await p.send('Performance.enable');
  const busy = async () => Object.fromEntries((await p.send('Performance.getMetrics')).metrics.map(m => [m.name, m.value]));
  const a = await busy(); await p.wait(2000); const b = await busy();
  const share = (b.TaskDuration - a.TaskDuration) / (b.Timestamp - a.Timestamp) * 100;
  console.log('work of the page with the fire and the snow: ' + share.toFixed(1) + ' %');
  ok(share < 15, 'the animation uses ' + share.toFixed(1) + ' %');
  await motion('reduce');
  await p.wait(200);
  const still = new Set();
  for (let i = 0; i < 5; i++) { still.add(await frame() + await flake()); await p.wait(70); }
  ok(still.size === 1, 'with animations reduced it stays still');
  const scales = async where => {
    for (const scale of [1, 1.25, 1.5, 1.75, 2]) {
      await p.resize(1179, 740, scale);
      await p.resize(1180, 740, scale);
      await p.wait(300);
      const px = await p.js(`(() => { const f = document.querySelector('${where} .fire'); return f.getBoundingClientRect().width / 26 * devicePixelRatio; })()`);
      ok(Math.abs(px - Math.round(px)) < 0.02, `${where} a ${scale}x each pixel measures ${px.toFixed(3)}`);
    }
    await p.resize(1180, 740);
  };
  await scales('.camp');
  await p.click('Servers');
  await p.wait(200);
  await scales('.den');
  friend.destroy();

  // On turning off, the flame goes down and gives off smoke: that way it is not confused with the
  // three dots next to it.
  await motion('no-preference');
  writeFileSync(join(p.dir, 'bonfire', 'servidores', 'with-embers', 'servidor', 'slow.txt'), '6000');
  await p.click('With embers');
  await p.click('Turn off');
  await p.until(`document.querySelector('.camp .ebb')`, 'turning off');
  ok(await p.js(`!document.querySelector('.camp .wait')`), 'without the three waiting dots');
  const flame = new Set();
  for (let i = 0; i < 24; i++) {
    flame.add(await p.js(`new DOMMatrix(getComputedStyle(document.querySelector('.camp .ebb b')).transform).m42`));
    if (i % 4 === 0) await p.shot(`231-turning-off-${i / 4}`);
    await p.wait(70);
  }
  ok([...flame].every(y => y % 2 === 0) && flame.size >= 3, 'the flame goes down pixel by pixel: ' + [...flame].join(' '));
  await p.click('Settings');
  await p.resize(360, 700);
  await p.wait(300);
  await p.shot('231-turning-off-narrow');
  await p.resize(1180, 740);
  await p.click('Servers');
  await p.wait(200);
  await p.shot('231-turning-off-home');
  ok(await p.js(`!!document.querySelector('.tile .ebb')`), 'on the home page too');
});
