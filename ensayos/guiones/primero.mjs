// La primera vez que se abre: portada, crear un servidor de cero e instalarlo.
import { run } from '../mando.mjs';
import { apagado } from '../pasos.mjs';

await run({ env: { ENSAYO_LENTO: '40' } }, async (p, ok) => {
  await p.text('Juega con tus amigos');
  await p.resize(1180, 740);
  await p.shot('01-portada');
  ok(await p.js('document.fonts.check("22px \\"Departure Mono\\"") && document.fonts.check("16px \\"Instrument Sans\\"")'), 'las letras cargan');
  await p.click('Crear servidor');
  await p.text('Cómo quieren jugar');
  await p.text('Descarga de Minecraft');
  await p.shot('02-crear', { full: true });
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
