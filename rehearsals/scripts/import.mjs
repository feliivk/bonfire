// Traer un servidor que ya se tenía y encenderlo tal cual.
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, apagar, elegir, encender, mundo } from '../steps.mjs';
import { anchos } from '../review.mjs';

await run({ env: { ENSAYO_PC: '1' } }, async (p, ok) => {
  await p.resize(1180, 740);
  const own = join(p.dir, 'pc', 'Servidores', 'cursed-walking');
  const before = readFileSync(join(own, 'server.properties'), 'utf8');
  await p.click('Crear servidor');
  await p.click('Importar');
  await p.text('Cursed walking');
  await p.wait(200);
  await p.shot('42-importar');
  await p.click('css:.hit');
  await p.text('Se hace una copia');
  ok(await p.js(`document.querySelector('#nombre').value`) === 'Cursed walking', 'propone su nombre');
  ok(!(await p.js(`!!document.querySelector('.summary input[type=checkbox]')`)), 'sus condiciones ya estaban aceptadas');
  await p.shot('43-revisar', { full: true });
  await p.click('css:.summary .btn-main');
  await apagado(p, 'importado');
  await p.shot('44-importado');
  await p.click('Mods');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 4`, 'sus cuatro mods');
  await p.shot('45-sus-mods');
  ok(await p.js(`[...document.querySelectorAll('td.mod-site')].map(e => e.innerText).sort().join()`) === 'CurseForge,Modrinth,Modrinth,Sin reconocer', 'se sabe de dónde salió cada uno: ' + await p.js(`[...document.querySelectorAll('td.mod-site')].map(e => e.innerText).join()`));
  ok(!(await p.js(`document.querySelector('main').innerText.includes('Reconocerlos')`)), 'y no pide buscarlos otra vez');
  await encender(p);
  await p.wait(400);
  await p.shot('47-importado-encendido');
  ok(readFileSync(join(own, 'server.properties'), 'utf8') === before, 'el original no cambió');
  await apagar(p);

  // Un zip del que no se sabe la versión.
  const odd = join(p.dir, 'raro');
  mkdirSync(odd, { recursive: true });
  writeFileSync(join(odd, 'server.jar'), 'nada');
  writeFileSync(join(odd, 'start.bat'), 'java -Xmx2G -jar server.jar nogui\r\n');
  writeFileSync(join(odd, 'server.properties'), 'server-ip=127.0.0.1\nserver-port=25599\n');
  await p.click('Crear servidor');
  await p.click('Importar');
  elegir(p, odd);
  await p.click('Elegir una carpeta');
  await p.text('No encontré la versión');
  await p.click('css:.summary .btn-main');
  await p.wait(200);
  ok(await p.js(`document.activeElement.id`) === 'version', 'lleva a lo que falta: ' + await p.js(`document.activeElement.outerHTML.slice(0, 200)`));
  await p.shot('48-sin-version', { full: true });

  // El mundo puede estar en otra carpeta, o no estar.
  const look = anchos(p, ok);
  const review = async (path, button) => {
    await p.click('Crear servidor');
    await p.click('Importar');
    if (await p.js(`document.querySelector('main').innerText.includes('Elegir otro')`)) await p.click('Elegir otro');
    elegir(p, path);
    await p.click(button);
    await p.text('Se hace una copia');
    await p.wait(200);
    return p.js(`document.querySelector('main').innerText`);
  };
  const far = join(p.dir, 'lejos');
  mkdirSync(join(far, 'servidor'), { recursive: true });
  writeFileSync(join(far, 'servidor', 'paper-26.3-12.jar'), 'nada');
  writeFileSync(join(far, 'servidor', 'start.bat'), 'java -Xmx2G -jar paper-26.3-12.jar nogui\r\n');
  const named = name => writeFileSync(join(far, 'servidor', 'server.properties'), `server-ip=127.0.0.1\nlevel-name=${name}\n`);
  mundo(join(far, 'mundos'), 'aldea', { name: 'Aldea', version: '26.3', played: 1766000000000 });
  named('../mundos/aldea');
  const away = await review(join(far, 'servidor'), 'Elegir una carpeta');
  ok(away.includes('Su mundo está en otra carpeta'), 'dice dónde está el mundo');
  ok(!away.includes('ábrelo solo si te fías'), 'de lo que ya está en el PC no avisa');
  await p.shot('49-mundo-fuera', { full: true });
  await look('mundo-fuera', [320]);
  named('../mundos/otra');
  const lost = await review(join(far, 'servidor'), 'Elegir una carpeta');
  ok(lost.includes('Falta su mundo') && lost.includes('../mundos/otra'), 'avisa de que falta el mundo');
  await p.shot('49b-mundo-perdido', { full: true });
  await look('mundo-perdido', [320]);

  // Un archivo suele ser de otra persona, y un servidor es un programa.
  const zip = join(p.dir, 'de-alguien.zip');
  execFileSync(join(process.env.SystemRoot, 'System32', 'tar.exe'), ['-a', '-c', '-f', zip, '-C', join(far, 'servidor'), '.']);
  const foreign = await review(zip, 'Elegir un archivo');
  ok(foreign.includes('ábrelo solo si te fías'), 'recuerda que es un programa');
  await p.shot('49c-de-otra-persona', { full: true });
  // Pulsar otra vez lo mismo no descarta lo elegido.
  await p.click('css:.segments label:has(input:checked)');
  await p.wait(200);
  ok(await p.js(`document.querySelector('main').innerText.includes('Se hace una copia')`), 'sigue lo que se eligió');

  // Un modpack puede llevar dentro mods de quien lo hizo.
  const pack = join(p.dir, 'modpack'), index = { formatVersion: 1, game: 'minecraft', versionId: '1', name: 'De alguien', files: [], dependencies: { minecraft: '26.3', 'fabric-loader': '0.17.2' } };
  mkdirSync(join(pack, 'overrides', 'mods'), { recursive: true });
  writeFileSync(join(pack, 'modrinth.index.json'), JSON.stringify(index));
  writeFileSync(join(pack, 'overrides', 'mods', 'suyo.jar'), 'nada');
  const packed = join(p.dir, 'de-alguien-pack.zip');
  execFileSync(join(process.env.SystemRoot, 'System32', 'tar.exe'), ['-a', '-c', '-f', packed, '-C', pack, '.']);
  const inside = await review(packed, 'Elegir un archivo');
  ok(inside.includes('Trae mods, que son programas'), 'también en un modpack');
  await p.shot('49d-modpack-de-otra-persona', { full: true });

  // Lo que exportó otro bonfire: un dibujo inventado y dos veces el mismo mod.
  const theirs = join(p.dir, 'de-otro-bonfire');
  const mine = JSON.parse(readFileSync(join(p.dir, 'bonfire/servidores/cursed-walking/bonfire.json'), 'utf8'));
  mkdirSync(join(theirs, 'servidor'), { recursive: true });
  writeFileSync(join(theirs, 'servidor', 'server.properties'), 'server-ip=127.0.0.1\n');
  writeFileSync(join(theirs, 'bonfire.json'), JSON.stringify({ ...mine, name: 'De otro', icon: { drawing: '../../%FF' }, addons: [...mine.addons, ...mine.addons] }));
  await review(theirs, 'Elegir una carpeta');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.until(`document.querySelector('h1')?.innerText === 'De otro'`, 'que se importe');
  await p.wait(500);
  ok(!p.ended(), 'la ventana sigue');

  // Una imagen de otra página no se pide: podría mandar a cualquier parte.
  const asked = await p.js(`new Promise(r => {
    document.addEventListener('securitypolicyviolation', e => r(e.effectiveDirective), { once: true });
    new Image().src = 'http://127.0.0.1:9/x.png';
    setTimeout(() => r('la pidió'), 3000);
  })`);
  ok(asked === 'img-src', 'el navegador tampoco la pediría: ' + asked);
});
