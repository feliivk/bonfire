// Traer un servidor que ya se tenía y encenderlo tal cual.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../mando.mjs';
import { apagado, apagar, elegir, encender } from '../pasos.mjs';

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
  await p.click('css:.tab:nth-child(3)');
  await p.until(`document.querySelectorAll('.mods tbody tr').length === 4`, 'sus cuatro mods');
  await p.shot('45-sus-mods');
  ok(await p.js(`[...document.querySelectorAll('td.mod-site')].map(e => e.innerText).sort().join()`) === 'Modrinth,Modrinth,Sin reconocer,Sin reconocer', 'se sabe de dónde salió cada uno: ' + await p.js(`[...document.querySelectorAll('td.mod-site')].map(e => e.innerText).join()`));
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
});
