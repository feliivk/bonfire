// Las reglas del juego, el nombre, el horario, las plantillas, reiniciar y borrar.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../mando.mjs';
import { apagar, crear, encender } from '../pasos.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  await crear(p, 'Isla de Ñandú', { flame: 'musgo' });
  const files = join(p.dir, 'bonfire', 'servidores', 'isla-de-nandu');
  const record = () => JSON.parse(readFileSync(join(files, 'bonfire.json'), 'utf8'));
  await p.click('Ajustes');
  const sections = await p.js(`[...document.querySelectorAll('.sections button')].map(b => b.innerText)`);
  console.log('grupos:', sections.join(', '));
  const go = async name => { await p.js(`[...document.querySelectorAll('.sections button')].find(b => b.innerText === '${name}').click()`); await p.wait(120); };
  for (const [i, name] of sections.entries()) {
    await go(name);
    await p.wait(name === 'General' ? 400 : 50);
    await p.shot(`70-ajustes-${i + 1}`, { full: true });
  }

  // Un interruptor se guarda al tocarlo.
  await go(sections[0]);
  await p.click('css:.settings .switch');
  await p.wait(200);
  ok(Object.keys(record().settings).length > 0, 'el ajuste queda guardado');

  // El nombre, con Intro. Vacío no se acepta y vuelve lo que había.
  await go('General');
  await p.type('css:.settings .input', 'Isla nueva');
  await p.key('Enter', 'Enter', 13);
  await p.until(`document.querySelector('h1').innerText === 'Isla nueva'`, 'nombre nuevo');
  ok(record().name === 'Isla nueva', 'el nombre queda guardado');
  await p.type('css:.settings .input', '');
  await p.key('Enter', 'Enter', 13);
  await p.wait(250);
  ok(await p.js(`document.querySelector('.settings .input').value`) === 'Isla nueva', 'un nombre vacío se deshace');

  await go('Horario');
  await p.click('css:.settings .switch');
  await p.text('Lo próximo');
  await p.click('css:.days label:nth-child(1) input');
  await p.wait(200);
  await p.shot('71-horario');
  ok(record().schedule?.days?.[0] === false && record().schedule.days[1] === true, 'los días quedan guardados');

  await go('Carpeta y más');
  await p.type('css:#plantilla', 'La nuestra');
  await p.click('Guardar');
  await p.wait(250);
  ok(await p.js(`document.querySelector('#plantilla').placeholder`) === 'Guardada', 'la plantilla se guardó');

  // Encendido, una regla se aplica en el acto y lo demás pide reiniciar.
  await encender(p);
  await go(sections[0]);
  await p.click('css:.settings .switch');
  await p.wait(300);
  ok(!(await p.js(`!!document.querySelector('.notice')`)), 'una regla se aplica sin reiniciar');
  await go('Servidor');
  await p.click('css:.settings .stepper .btn:last-of-type');
  await p.text('Hay cambios que se aplican al reiniciar');
  await p.shot('72-pide-reiniciar');
  await p.click('Reiniciar');
  await p.gone('Hay cambios que se aplican al reiniciar');
  await p.until(`document.querySelector('.camp').dataset.light === 'high'`, 'encendido otra vez');
  await p.wait(550);
  await apagar(p);

  // La plantilla nueva sale al crear otro.
  await p.click('Crear servidor');
  await p.text('La nuestra');
  await p.click('Isla nueva');
  await p.click('Ajustes');
  await go('Carpeta y más');
  await p.click('css:.settings .btn-danger');
  await p.text('¿Borrar «Isla nueva»?');
  await p.wait(350);
  await p.shot('73-borrar');
  await p.click('Cancelar');
  await p.gone('¿Borrar «Isla nueva»?');
  await p.click('css:.settings .btn-danger');
  await p.click('css:.dialog .btn-danger');
  await p.until(`!document.querySelector('.camp-name .status') || !document.body.innerText.includes('Isla nueva')`, 'borrado');
  ok(!existsSync(join(files, 'bonfire.json')), 'ya no está');
});
