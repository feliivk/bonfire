// Seguir en un servidor un mundo que ya se tenía, y cerrar con él encendido.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { out, run } from '../mando.mjs';
import { apagado, encender, jugar, mundo, puerto } from '../pasos.mjs';

const home = join(out, 'mundo-propio-mundos'), saves = join(home, '.minecraft', 'saves'), day = 864e5;
rmSync(home, { recursive: true, force: true });
mundo(saves, 'casa', { name: 'La casa del lago', version: '26.2.1', played: Date.now() - day });
mundo(saves, 'viejo', { name: 'Mundo de 2021', version: '1.17.1', played: Date.now() - 1500 * day });
mundo(saves, 'nuevo', { name: 'Pruebas', version: '99.1', played: Date.now() - 30 * day });

await run({ env: { APPDATA: home } }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('Crear servidor');
  await p.text('Descarga de Minecraft');
  await p.type('css:#nombre', 'La casa del lago');
  await p.click('Seguir uno que ya tengo');
  await p.text('Mundo de 2021');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.text('Elige qué mundo quieres usar');
  await p.shot('95-mundo-propio', { full: true });
  ok(await p.js(`[...document.querySelectorAll('.worlds input')].filter(i => i.disabled).length`) === 1, 'el de una versión más nueva no se puede elegir');
  await p.click('css:.worlds .option');
  await p.click('css:.summary .btn-main');
  await apagado(p, 'instalado');
  const world = join(p.dir, 'bonfire', 'servidores', 'la-casa-del-lago', 'servidor', 'world');
  ok(readFileSync(join(world, 'level.dat')).equals(readFileSync(join(saves, 'casa', 'level.dat'))), 'el mundo queda copiado');
  ok(existsSync(join(saves, 'casa', 'region', 'r.0.0.mca')), 'el original sigue en su sitio');

  // Cerrar con el servidor encendido: pregunta, guarda y cierra.
  await encender(p);
  const friend = await jugar(await puerto(p), 'Marta');
  await p.text('Marta está jugando');
  const close = () => execFileSync('taskkill', ['/PID', String(p.app.pid)], { stdio: 'ignore' });
  close();
  await p.text('¿Cerrar bonfire?');
  await p.wait(400);
  await p.shot('96-cerrar');
  await p.click('Cancelar');
  await p.gone('¿Cerrar bonfire?');
  ok(!p.ended(), 'al cancelar sigue abierto');
  close();
  await p.text('¿Cerrar bonfire?');
  await p.wait(350);
  await p.click('Apagar y cerrar').catch(() => {});
  for (let i = 0; i < 100 && !p.ended(); i++) await p.wait(50);
  ok(p.ended(), 'se cierra solo al terminar');
  ok(readFileSync(join(world, '..', 'ordenes.txt'), 'utf8').includes('stop'), 'el servidor se apagó por las buenas');
  friend.destroy();
});
