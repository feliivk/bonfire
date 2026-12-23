// «Jugar»: el launcher se abre ya dentro del servidor. Si no está claro con
// cuál, se elige una vez.
import { copyFileSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, crear, encender, jugar, orden, puerto } from '../steps.mjs';
import { anchos } from '../review.mjs';

const button = `document.querySelector('.camp-head .row .btn')`;
const libre = p => p.until(`${button}?.innerText.trim() === 'Jugar'`, 'que el botón vuelva a ser «Jugar»', 16000);
const names = `[...document.querySelectorAll('.dialog .hit strong')].map(e => e.innerText).join()`;

/** Una instancia de Prism Launcher sin mods. */
function instancia(p, folder, version) {
  const dir = join(p.dir, 'pc/instances', folder);
  mkdirSync(join(dir, 'minecraft'), { recursive: true });
  writeFileSync(join(dir, 'mmc-pack.json'), JSON.stringify({ formatVersion: 1, components: [{ uid: 'net.minecraft', version }] }));
  writeFileSync(join(dir, 'instance.cfg'), `[General]\nname=${folder}\n`);
}

/** Lo que se le pidió al launcher. Nada, si no se abrió. */
async function pedido(p, ms = 5000) {
  const file = join(p.dir, 'pc/abierto.txt');
  for (let i = 0; i < ms / 50; i++) {
    const said = existsSync(file) ? readFileSync(file, 'utf8') : '';
    if (said.endsWith('.')) { rmSync(file); return said.slice(0, -1); }
    await p.wait(50);
  }
}

await run({ env: { ENSAYO_PC: '1' } }, async (p, ok) => {
  const look = anchos(p, ok);
  await p.resize(1180, 740);
  await crear(p, 'Noche de viernes');
  ok(!await p.js(`!!${button} && ${button}.innerText.includes('Jugar')`), 'apagado no se ofrece jugar');
  await encender(p);
  const address = await puerto(p);
  const oranges = () => p.js(`[...document.querySelectorAll('.stage .btn-main')].filter(e => e.getClientRects().length).map(e => e.innerText.trim()).join()`);
  ok(await oranges() === 'Invitar', 'sin amigos, lo primero es invitar');

  // Ninguna instancia es de esta versión: se elige un launcher, y solo se abre.
  await p.click('Jugar');
  await p.text('¿Con qué quieres jugar?');
  await p.until(`${names} === 'Prism Launcher,Modrinth App'`, 'los launchers del PC');
  await p.wait(300);
  await p.shot('190-jugar-launchers');
  await look('jugar-launchers', [320, 414]);
  await p.click('css:.dialog .hit');
  await p.text('En Multijugador, «Noche de viernes» sale solo.');
  ok(existsSync(join(p.dir, 'pc/argumentos.txt')) && await pedido(p, 300) === undefined, 'se abre el launcher, sin nada más');
  ok(await p.js(`${button}.innerText.includes('Abriendo')`), 'el botón dice que se está abriendo');
  await p.shot('191-jugar-abriendo');

  // Al aparecer una que sirve, entra directo sin preguntar.
  instancia(p, 'Sin mods', '26.3');
  await libre(p);
  await p.click('Jugar');
  ok(await pedido(p) === `--launch|Sin mods|--server|${address}`, 'abre la instancia dentro del servidor');
  ok(!await p.js(`!!document.querySelector('dialog[open]')`), 'y no pregunta nada');

  // Para usar otra, el menú.
  instancia(p, 'Con amigos', '26.3');
  await p.click('css:.camp-head .btn-icon');
  await p.click('Elegir con qué jugar…');
  await p.until(`${names} === 'Con amigos,Sin mods,Prism Launcher,Modrinth App'`, 'las dos instancias');
  await p.wait(300);
  await p.shot('192-jugar-elegir');
  await look('jugar-elegir', [320]);
  await p.click('Con amigos');
  ok(await pedido(p) === `--launch|Con amigos|--server|${address}`, 'abre la elegida');
  await p.until(`!document.querySelector('dialog[open]')`, 'que se cierre la ventana');
  await look('jugar-abriendo', [320]);
  await p.click('Consola');
  await look('jugar-consola', [320]);
  await p.click('Amigos');

  // Con un amigo invitado, lo primero es mandarle el código; después, jugar.
  await p.type('css:#invitar', 'Marta');
  await p.click('Invitar');
  await p.text('juego-');
  ok(await oranges() === 'Copiar mensaje', 'primero, mandar el código: ' + await oranges());
  await p.click('Marta');
  await p.wait(200);
  ok(await oranges() === 'Abriendo', 'con la ficha cerrada, jugar: ' + await oranges());
  const me = await jugar(address, 'Berta');
  await p.text('Berta está jugando');
  me.destroy();
  await p.gone('Berta está jugando');
  await p.click('Apagar');
  await apagado(p);
});

// Con un modpack, la instancia tiene que llevar los mismos mods.
await run({ name: 'jugar-mods', env: { ENSAYO_PC: '1' } }, async (p, ok) => {
  const mods = join(p.dir, 'pc/instances/Cursed Walking/minecraft/mods');
  // El que no está en ninguna página se pone a mano en los dos sitios.
  copyFileSync(join(p.dir, 'pc/Servidores/cursed-walking/mods/propio.jar'), join(mods, 'propio.jar'));
  await p.resize(1180, 740);
  await p.click('Crear servidor');
  await p.click('Importar');
  await p.click('css:.hit');
  await p.text('Se hace una copia');
  await p.click('css:.summary .btn-main');
  await apagado(p, 'importado');
  await encender(p);
  const address = await puerto(p);
  await p.click('Jugar');
  ok(await pedido(p) === `--launch|Cursed Walking|--server|${address}`, 'con los mismos mods no se pregunta');

  // Si uno cambia de versión, se avisa antes de abrirlo.
  renameSync(join(mods, 'jei-1.0.jar'), join(mods, 'jei-0.9.jar'));
  await p.click('css:.camp-head .btn-icon');
  await p.click('Elegir con qué jugar…');
  await p.text('Le falta un mod');
  await p.wait(300);
  await p.shot('193-jugar-modpack');
  await anchos(p, ok)('jugar-modpack', [320, 768]);
  await p.click('Cursed Walking');
  ok(await pedido(p) === `--launch|Cursed Walking|--server|${address}`, 'se puede abrir aunque le falte uno');
});

// El servidor de un amigo se abre igual, con la dirección que tiene en este PC.
await run({ name: 'jugar-amigo', env: { ENSAYO_PC: '1', ENSAYO_AMIGO: '27421' } }, async (p, ok) => {
  await p.resize(1180, 740);
  instancia(p, 'Con amigos', '26.3');
  await p.text('La isla de Marta');
  await p.click('css:.tile-open');
  orden(p, 'amigo.txt', 'encender');
  await p.until(`document.querySelector('.camp').dataset.light === 'high' && ${button}?.innerText.trim() === 'Jugar'`, 'que se pueda jugar', 20000);
  ok(await p.js(`[...document.querySelectorAll('.stage .btn-main')].length`) === 1, 'un solo botón naranja');
  await p.shot('194-jugar-amigo');
  await anchos(p, ok)('jugar-amigo', [320, 414, 768]);
  const address = await puerto(p);
  await p.click('Jugar');
  ok(await pedido(p) === `--launch|Con amigos|--server|${address}`, 'abre su servidor');

  // Si el suyo lleva mods, primero hay que instalarlos: el launcher recibe el paquete.
  orden(p, 'amigo.txt', 'mods');
  await p.text('instala los mismos mods');
  await p.click('css:.camp-head .btn-icon');
  await p.click('Elegir con qué jugar…');
  await p.text('Ningún Minecraft de este PC lleva los mods del servidor.');
  await p.wait(300);
  await p.shot('195-jugar-sin-mods');
  await anchos(p, ok)('jugar-sin-mods', [320]);
  await p.key('Escape', 'Escape', 27);
  await p.gone('¿Con qué quieres jugar?');
  await p.click('Preparar para mi launcher');
  await p.text('Listo para tu launcher');
  await p.wait(300);
  await p.shot('196-paquete-launcher');
  await anchos(p, ok)('paquete-launcher', [320, 414]);
  await p.click('Abrir en Prism Launcher');
  ok(await pedido(p) === `--import|${join(p.dir, 'bonfire/paquetes/La isla de Marta.mrpack')}`, 'Prism recibe el paquete');
});
