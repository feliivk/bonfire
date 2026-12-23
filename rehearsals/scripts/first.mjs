// La primera vez que se abre: portada, crear un servidor de cero e instalarlo.
import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagado, navegador } from '../steps.mjs';

await run({ env: { ENSAYO_LENTO: '40' } }, async (p, ok) => {
  await p.text('Juega con tus amigos');
  await p.resize(1180, 740);
  await p.shot('01-portada');
  ok(await p.js('document.fonts.check("22px \\"Departure Mono\\"") && document.fonts.check("16px \\"Instrument Sans\\"")'), 'las letras cargan');
  await p.click('Crear servidor');
  await p.text('Cómo quieren jugar');
  await p.text('Descarga de Minecraft');
  await p.shot('02-crear', { full: true });
  // Al cambiar de tipo no se pregunta por una versión que solo tiene el otro.
  await p.js(`[...document.querySelectorAll('.create label')].find(l => l.innerText.startsWith('Forge')).click()`);
  await p.text('Descarga de Forge');
  await p.click('Original');
  await p.text('Descarga de Minecraft');
  const trouble = await p.js(`document.querySelector('.toast')?.innerText ?? document.querySelector('main').innerText.match(/.*Reintentar/)?.[0]`);
  ok(!trouble, 'cambiar de tipo no da errores: ' + trouble);
  // Las condiciones se leen en el navegador, también con la rueda, y leerlas no es
  // aceptarlas.
  const link = 'css:.summary a.link', terms = 'https://aka.ms/MinecraftEULA';
  await p.click(link);
  ok(navegador(p) === terms, 'el enlace pasa por el navegador de mentira: ' + navegador(p));
  rmSync(join(p.dir, 'navegador.txt'));
  await p.wait(1000);
  await p.press(link, 'middle');
  ok(navegador(p) === terms, 'con la rueda, igual: ' + navegador(p));
  ok(!(await p.js(`document.querySelector('.summary input[type=checkbox]').checked`)), 'leerlas no las acepta');
  await p.type('css:#nombre', 'Mundo de los viernes');
  await p.click('css:.create [data-flame=alma] input');
  await p.shot('03-crear-nombre');
  await p.click('css:.summary input[type=checkbox]');
  await p.click('css:.summary .btn-main');
  await p.text('Instalando');
  await p.wait(350);
  await p.shot('04-instalando');
  await p.click('Servidores');
  await p.wait(200);
  ok(await p.js(`document.querySelectorAll('.tile .track').length`) === 1, 'en la portada se ve cuánto lleva');
  await p.shot('05-inicio-instalando');
  await p.click('css:.tile-open');
  await apagado(p, 'instalado');
  await p.wait(300);
  await p.shot('06-apagado');
});
