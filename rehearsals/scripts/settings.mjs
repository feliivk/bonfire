// Las reglas del juego, el nombre, el horario, las plantillas, reiniciar y borrar.
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { run } from '../remote.mjs';
import { apagar, crear, encender } from '../steps.mjs';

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
  // Si no se puede guardar, el día y la hora se quedan como están de verdad.
  const hour = `document.querySelector('#horario-on')`, day = n => `document.querySelector('.days label:nth-child(${n}) input').checked`;
  mkdirSync(join(files, 'bonfire.json.tmp'));
  await p.click('css:.days label:nth-child(2) input');
  await p.text('No se pudo guardar');
  await p.wait(150);
  ok(await p.js(day(2)), 'el día no cambia si no se guardó');
  await p.js(`(e => { e.value = '07:30'; e.dispatchEvent(new Event('change', { bubbles: true })); })(${hour})`);
  await p.until(`${hour}.value === '18:00'`, 'ni la hora');
  while (await p.js(`!!document.querySelector('.toast')`)) await p.click('css:.toast button');
  rmSync(join(files, 'bonfire.json.tmp'), { recursive: true });
  await p.click('css:.days label:nth-child(2) input');
  await p.until(`!${day(2)}`, 'y después sí');
  await p.click('css:.days label:nth-child(2) input');
  await p.wait(150);
  ok(record().schedule.days[1] === true, 'queda como estaba');
  // Una hora borrada no vale: vuelve la que había.
  await p.js(`(e => { e.value = ''; e.dispatchEvent(new Event('change', { bubbles: true })); })(${hour})`);
  await p.until(`${hour}.value === '18:00'`, 'vuelve la hora que había');
  // Al quitarlo y volver a ponerlo, sigue el que era.
  await p.click('css:.settings .switch');
  await p.until(`!document.querySelector('.days')`, 'sin horario');
  await p.click('css:.settings .switch');
  await p.until(`document.querySelector('.days label:nth-child(1) input')?.checked === false`, 'con los mismos días');

  await go('Carpeta y más');
  await p.type('css:#plantilla', 'La nuestra');
  await p.click('Guardar');
  await p.wait(250);
  ok(await p.js(`document.querySelector('#plantilla').placeholder`) === 'Guardada', 'la plantilla se guardó');
  // Con el mismo nombre se perdería la primera, así que se pregunta.
  await p.type('css:#plantilla', 'la nuestra');
  await p.click('Guardar');
  await p.text('¿Cambiar «La nuestra» por esta?');
  await p.wait(300);
  await p.shot('71b-otra-plantilla');
  await p.click('Cambiarla');
  await p.gone('¿Cambiar «La nuestra» por esta?');
  await p.until(`document.querySelector('#plantilla').value === ''`, 'queda la nueva');

  // Un programa dañado se baja otra vez, y lo demás no se toca.
  const program = join(files, 'servidor', 'server.jar');
  const whole = readFileSync(program);
  writeFileSync(program, 'a medias');
  await p.click('Descargar');
  await p.until(`!document.querySelector('.settings [aria-busy=true]')`, 'descargado');
  ok(readFileSync(program).equals(whole), 'el programa vuelve a estar entero');

  // Encendido, una regla se aplica en el acto y lo demás pide reiniciar.
  await encender(p);
  await go(sections[0]);
  await p.click('css:.settings .switch');
  await p.wait(300);
  ok(!(await p.js(`!!document.querySelector('.notice')`)), 'una regla se aplica sin reiniciar');
  await go('Servidor');
  await p.click('css:.settings .stepper .btn:last-of-type');
  await p.text('Hay cambios que se aplican al reiniciar');
  // Escribir un número no saca a nadie del campo.
  const number = `document.querySelector('.settings .stepper input')`;
  const more = 1 + +await p.js(`${number}.value`);
  await p.type('css:.settings .stepper input', String(more));
  await p.key('Enter', 'Enter', 13);
  await p.wait(250);
  ok(await p.js(`document.activeElement === ${number} && ${number}.value === '${more}'`), 'el campo sigue elegido');
  await p.shot('72-pide-reiniciar');
  await p.click('Reiniciar');
  await p.gone('Hay cambios que se aplican al reiniciar');
  await p.until(`document.querySelector('.camp').dataset.light === 'high'`, 'encendido otra vez');
  await p.wait(550);
  await apagar(p);

  // La plantilla nueva sale al crear otro.
  await p.click('Crear servidor');
  await p.text('la nuestra');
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
