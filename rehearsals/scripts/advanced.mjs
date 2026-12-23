// Cambiar la orden de arranque y server.properties sin abrir ningún archivo.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagar, crear, encender } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'A mi manera', { flame: 'lavanda' });
  const files = join(p.dir, 'bonfire', 'servidores', 'a-mi-manera', 'servidor');
  const go = async name => { await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`); await p.wait(150); };
  const write = async (field, text) => { await p.type('css:#' + field, text); await p.key('Tab', 'Tab', 9); await p.wait(250); };
  const command = () => p.js(`document.querySelector('.command code').innerText`);
  await p.click('Ajustes');
  await go('Arranque');
  await p.shot('80-arranque', { full: true });
  ok((await command()).includes('-Xmx'), 'se ve la orden completa');

  // Un Java que no existe no se guarda, y dice por qué.
  await write('arranque-java', 'C:\\no\\existe\\java.exe');
  await p.text('Ahí no hay ningún Java');
  await p.shot('81-java-mal');
  ok(await p.js(`document.querySelector('#arranque-java').value`) === '', 'vuelve lo que había');
  await p.js(`document.querySelector('.toast .btn')?.click()`);

  await write('arranque-jvm', '-XX:+UseZGC -Dmi.opcion="con espacio"');
  // El mundo lo pone bonfire: dicho dos veces, no se sabría cuál es.
  await write('arranque-args', '--world-dir otro');
  await p.text('Quita «--world-dir otro»');
  ok(await p.js(`document.querySelector('#arranque-args').value`) === '', 'el mundo no se cambia por ahí');
  await p.js(`document.querySelector('.toast .btn')?.click()`);
  await write('arranque-args', '--safeMode --bonusChest');
  ok((await command()).includes('-XX:+UseZGC'), 'la orden cambia: ' + await command());
  await p.shot('82-arranque-propio', { full: true });
  await encender(p);
  const args = readFileSync(join(files, 'argumentos.txt'), 'utf8').split('\n');
  ok(args.includes('-XX:+UseZGC') && args.includes('-Dmi.opcion=con espacio'), 'así se enciende');
  ok(args.slice(-2).join(' ') === '--safeMode --bonusChest', 'los argumentos van al final: ' + args.slice(-3).join(' '));
  await apagar(p);
  await p.click('Volver a lo recomendado');
  await p.until(`document.querySelector('#arranque-jvm').value === '' && document.querySelector('#arranque-args').value === ''`, 'todo de fábrica');

  // Las propiedades: primero los interruptores, con su nombre y su clave.
  await go('server.properties');
  await p.wait(200);
  await p.shot('83-propiedades', { full: true });
  const kinds = await p.js(`[...document.querySelectorAll('.settings .setting')].map(s => s.querySelector('.switch') ? 0 : 1)`);
  ok(kinds.length > 20 && kinds.join('') === [...kinds].sort().join(''), `${kinds.length} propiedades, primero los interruptores`);
  const line = key => readFileSync(join(files, 'server.properties'), 'utf8').match(new RegExp('^' + key.replace(/\./g, '\\.') + '=(.*)$', 'm'))?.[1]?.trim();
  await p.type('css:#filtrar', 'flight');
  await p.wait(200);
  await p.shot('84-filtrada');
  const before = line('allow-flight');
  await p.click('css:.settings .switch');
  await p.wait(300);
  ok(['true', 'false'].includes(line('allow-flight')) && line('allow-flight') !== before, `el interruptor escribe el archivo: ${before} → ${line('allow-flight')}`);
  await p.type('css:#filtrar', 'rcon.password');
  await p.wait(200);
  ok(await p.js(`document.querySelector('.settings .setting input')?.type`) === 'password', 'las contraseñas no se enseñan');
  await p.type('css:#filtrar', 'zzzz');
  await p.text('Ninguna coincide con «zzzz»');
  ok(existsSync(files), 'sigue en su sitio');
});
