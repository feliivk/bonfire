// Cerrar con algo en marcha: esconderse junto al reloj, volver, apagar y terminar
// lo que esté a medias.
import { spawn } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { out, program, run } from '../mando.mjs';
import { contesta, crear, encender, jugar, puerto, windows } from '../pasos.mjs';
import { anchos } from '../revisa.mjs';

const seen = (p, yes) => p.until(`document.visibilityState === '${yes ? 'visible' : 'hidden'}'`, yes ? 'que vuelva' : 'que se esconda');
const close = async p => { windows(p, 'cerrar'); await p.text('¿Cerrar bonfire?'); await p.wait(300); };
const hide = async p => { await close(p); await p.click('Esconder'); await seen(p, false); };
const ended = async (p, ms = 20000) => { for (let i = 0; i < ms / 50 && !p.ended(); i++) await p.wait(50); return p.ended(); };
/** Las piezas del menú llevan números seguidos, y se hace uno nuevo cada vez. */
const menu = (times, piece) => `menu ${1000 + 4 * (times - 1) + piece}`;
const OPEN = 0, LEAVE = 2;

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Mundo de los viernes');
  await encender(p);
  const address = await puerto(p), steve = await jugar(address, 'Steve');
  await p.text('Steve está jugando');

  await close(p);
  ok(await p.js(`document.querySelector('dialog').innerText.includes('Hay una persona jugando, y saldrá.')`), 'avisa de quien juega');
  await p.shot('170-cerrar');
  await anchos(p, ok)('cerrar', [320, 414]);
  await p.click('Cancelar');
  await p.gone('¿Cerrar bonfire?');
  ok(await contesta(p, 'alt') === '1', 'soltar Alt no deja la página parada');

  // «Cerrar ventana» desde la barra de tareas, con ella minimizada: vuelve a preguntar.
  ok(await contesta(p, 'minimizar') === 'barra', 'se minimiza');
  await close(p);
  ok(await contesta(p, 'donde') === 'sigue', 'la pregunta se ve');
  await p.click('Cancelar');
  await p.gone('¿Cerrar bonfire?');

  // Con otro diálogo a la vista, la pregunta sale encima.
  await p.click('css:.brand');
  await p.text('No hay una versión más nueva');
  await close(p);
  ok(await p.js(`document.querySelectorAll('dialog[open]').length`) === 2, 'pregunta aunque haya otro diálogo abierto');
  await p.shot('170-cerrar-encima');
  await p.click('Cancelar');
  await p.gone('¿Cerrar bonfire?');
  await p.key('Escape', 'Escape', 27);
  await p.until(`!document.querySelector('dialog')`, 'todo cerrado');

  // El botón derecho, solo donde hay algo que copiar.
  const right = q => p.js(`(e => { const c = new MouseEvent('contextmenu', { bubbles: true, cancelable: true }); e.dispatchEvent(c); return c.defaultPrevented; })(document.querySelector('${q}'))`);
  ok(!await right('.address') && await right('.camp-name'), 'se puede copiar con el botón derecho donde toca');

  await hide(p);
  await p.wait(500);
  (await jugar(address, 'Marta')).destroy();
  ok(!steve.destroyed, 'escondida, la partida sigue');
  windows(p, menu(1, OPEN));
  await seen(p, true);
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'vuelve sin la pregunta');
  await p.text('Steve está jugando');

  // Abrir bonfire otra vez trae la que estaba escondida.
  await hide(p);
  const again = spawn(program, [p.dir], { stdio: 'ignore' });
  const code = await new Promise(r => again.on('exit', r));
  await seen(p, true);
  ok(code === 0, 'la segunda le cede el sitio a la primera');

  // Con gente dentro, el menú del icono también pregunta.
  await hide(p);
  windows(p, menu(3, LEAVE));
  await seen(p, true);
  await p.text('¿Cerrar bonfire?');
  await p.click('Apagar y cerrar');
  ok(await ended(p), 'apaga y se cierra');
  steve.destroy();
});

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('Mundo de los viernes');
  await encender(p);
  const address = await puerto(p);
  // Al apagar el PC, Windows pregunta a cada programa si puede.
  await hide(p);
  windows(p, 'apagar-pc');
  ok(await ended(p), 'guarda y se cierra solo');
  ok(readFileSync(join(p.dir, 'ventana-dijo.txt'), 'utf8') === '0', 'le pide a Windows que espere');
  ok(await jugar(address, 'Nadie').then(() => false, () => true), 'el servidor ya no está');
  const home = join(p.dir, 'bonfire/servidores'), [id] = readdirSync(home);
  const last = JSON.parse(readFileSync(join(home, id, 'actividad.json'), 'utf8'))[0];
  ok(JSON.stringify(last.what).includes('Off'), 'y se apagó bien: ' + JSON.stringify(last.what));
});

// Al encender el PC, Windows lo abre ya escondido.
await run({ fresh: false, args: [join(out, 'esconder'), '--escondido'] }, async (p, ok) => {
  await p.wait(1200);
  ok(await p.js('document.visibilityState') === 'hidden', 'no se ve al abrirse');
  const again = spawn(program, [p.dir, '--escondido'], { stdio: 'ignore' });
  ok(await new Promise(r => again.on('exit', r)) === 0, 'si ya estaba, el segundo se va');
  await p.wait(300);
  ok(await p.js('document.visibilityState') === 'hidden', 'y no la enseña');
  windows(p, menu(1, OPEN));
  await seen(p, true);
  await p.resize(1180, 740);
  await p.click('Mundo de los viernes');
  await encender(p);
  await p.shot('171-tras-esconderse');
});

// Si el navegador se cae, la X sigue sirviendo: pregunta Windows en vez de la página.
await run({ fresh: false }, async (p, ok) => {
  await p.click('Mundo de los viernes');
  await encender(p);
  const address = await puerto(p);
  p.crash();
  await p.wait(500);
  windows(p, 'cerrar');
  ok(await ended(p), 'con la página caída también guarda y cierra');
  ok(p.log().includes('aviso: La ventana dejó de funcionar.'), 'y antes lo pregunta');
  ok(await jugar(address, 'Nadie').then(() => false, () => true), 'el servidor ya no está');
});

// Con un cambio a medias, primero se termina.
await run({ fresh: false, env: { ENSAYO_LENTO: '80' } }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('Mundo de los viernes');
  await p.click('Ajustes');
  await p.click('General');
  await p.text('Usa Paper 26.3');
  await p.choose('.settings select[aria-label="Versión nueva"]', '26.4.1');
  await p.click('Actualizar');
  await p.text('¿Pasar a la 26.4.1?');
  await p.click('css:.dialog .btn-main');
  await p.until(`document.querySelector('.track')`, 'que empiece');
  await close(p);
  ok(await p.js(`document.querySelector('dialog').innerText.includes('Antes se termina lo que se está haciendo en Mundo de los viernes.')`), 'avisa de lo que está a medias');
  await p.shot('171-cerrar-a-medias');
  await p.click('Cerrar');
  ok(await ended(p), 'lo termina y se cierra');
  const home = join(p.dir, 'bonfire/servidores'), [id] = readdirSync(home);
  const { version, build } = JSON.parse(readFileSync(join(home, id, 'bonfire.json'), 'utf8'));
  ok(version === '26.4.1' && build !== null, 'y queda entero: ' + version);
});
