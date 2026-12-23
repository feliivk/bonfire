// Empezar un servidor con un mapa que se descarga desde el navegador.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, bajar, encender, navegador } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('Crear servidor');
  await p.text('Descarga de Minecraft');
  await p.shot('97-mundo-nuevo', { full: true });
  await p.click('Usar un mapa descargado');
  await p.text('En Descargas no hay ninguno');
  await p.click('Buscar mapas en CurseForge');
  ok(navegador(p).includes('class=worlds'), 'abre la sección de mapas');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.text('Elige qué mapa quieres usar');
  bajar(p, 'La torre v2.zip');
  await p.text('Tu navegador está descargando algo');
  await p.text('La torre');
  await p.shot('97-mapa', { full: true });
  await p.click('css:.capped .option');
  await p.text('Es de la 1.20.1');
  await p.shot('97-mapa-elegido', { full: true });
  await p.click('css:.summary .btn-main');
  await apagado(p, 'instalado');
  ok(await p.js(`document.querySelector('.camp-name h1').textContent`) === 'La torre', 'se llama como el mapa');
  const files = join(p.dir, 'bonfire', 'servidores', 'la-torre', 'servidor');
  ok(existsSync(join(files, 'world', 'datapacks', 'reglas.zip')), 'el mapa llega entero');
  await encender(p);
  const lines = readFileSync(join(files, 'server.properties'), 'utf8');
  ok(/gamemode=adventure/.test(lines) && /enable-command-block=true/.test(lines), 'se juega como lo dejó quien lo hizo');
});
