// El fuego y la nieve se mueven, gastan poco y se quedan quietos si Windows lo
// pide; y cada píxel del dibujo ocupa píxeles enteros de la pantalla.
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { crear, encender, jugar, puerto } from '../steps.mjs';

await run({}, async (p, ok) => {
  const motion = value => p.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value }] });
  await motion('no-preference');
  await p.resize(1180, 740);
  await crear(p, 'Con brasas', { land: 'nieve' });
  await encender(p);
  const friend = await jugar(await puerto(p), 'Marta');
  await p.text('Marta');
  await p.wait(1200);
  const frame = () => p.js(`getComputedStyle(document.querySelector('.fire div')).transform`);
  const flake = () => p.js(`new DOMMatrix(getComputedStyle(document.querySelector('.camp-air')).transform).m42 / 3`);
  const seen = new Set(), falls = new Set();
  for (let i = 0; i < 12; i++) { seen.add(await frame()); falls.add(await flake()); await p.wait(70); }
  ok(seen.size >= 5, 'el fuego se mueve: ' + [...seen].join(' '));
  ok(falls.size >= 3 && [...falls].every(Number.isInteger), 'la nieve cae de píxel en píxel: ' + [...falls].join(' '));
  await p.send('Performance.enable');
  const busy = async () => Object.fromEntries((await p.send('Performance.getMetrics')).metrics.map(m => [m.name, m.value]));
  const a = await busy(); await p.wait(2000); const b = await busy();
  const share = (b.TaskDuration - a.TaskDuration) / (b.Timestamp - a.Timestamp) * 100;
  console.log('trabajo de la página con el fuego y la nieve: ' + share.toFixed(1) + ' %');
  ok(share < 15, 'la animación gasta ' + share.toFixed(1) + ' %');
  await motion('reduce');
  await p.wait(200);
  const still = new Set();
  for (let i = 0; i < 5; i++) { still.add(await frame() + await flake()); await p.wait(70); }
  ok(still.size === 1, 'con las animaciones reducidas se queda quieto');
  const scales = async where => {
    for (const scale of [1, 1.25, 1.5, 1.75, 2]) {
      await p.resize(1179, 740, scale);
      await p.resize(1180, 740, scale);
      await p.wait(300);
      const px = await p.js(`(() => { const f = document.querySelector('${where} .fire'); return f.getBoundingClientRect().width / 26 * devicePixelRatio; })()`);
      ok(Math.abs(px - Math.round(px)) < 0.02, `${where} a ${scale}x cada píxel mide ${px.toFixed(3)}`);
    }
    await p.resize(1180, 740);
  };
  await scales('.camp');
  await p.click('Servidores');
  await p.wait(200);
  await scales('.den');
  friend.destroy();

  // Al apagar, la llama baja y suelta humo: así no se confunde con los tres puntos de al lado.
  await motion('no-preference');
  writeFileSync(join(p.dir, 'bonfire', 'servidores', 'con-brasas', 'servidor', 'lento.txt'), '6000');
  await p.click('Con brasas');
  await p.click('Apagar');
  await p.until(`document.querySelector('.camp .ebb')`, 'apagándose');
  ok(await p.js(`!document.querySelector('.camp .wait')`), 'sin los tres puntos de esperar');
  const flame = new Set();
  for (let i = 0; i < 24; i++) {
    flame.add(await p.js(`new DOMMatrix(getComputedStyle(document.querySelector('.camp .ebb b')).transform).m42`));
    if (i % 4 === 0) await p.shot(`231-apagando-${i / 4}`);
    await p.wait(70);
  }
  ok([...flame].every(y => y % 2 === 0) && flame.size >= 3, 'la llama baja de píxel en píxel: ' + [...flame].join(' '));
  await p.click('Ajustes');
  await p.resize(360, 700);
  await p.wait(300);
  await p.shot('231-apagando-estrecho');
  await p.resize(1180, 740);
  await p.click('Servidores');
  await p.wait(200);
  await p.shot('231-apagando-portada');
  ok(await p.js(`!!document.querySelector('.tile .ebb')`), 'en la portada también');
});
