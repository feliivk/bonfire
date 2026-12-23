// Las capturas para enseñar bonfire, al doble de tamaño. Los servidores, los
// jugadores y la tienda de mods son inventados.
import { run } from '../remote.mjs';
import { crear, encender, jugar, puerto } from '../steps.mjs';

await run({}, async (p, ok) => {
  await p.resize(1180, 740);
  const quiet = async () => {
    await p.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 700, y: 5 });
    await p.js('document.activeElement.blur()');
    await p.wait(350);
  };
  const big = async name => {
    await p.resize(1180, 740, 2);
    await quiet();
    await p.shot(name);
    await p.resize(1180, 740);
  };
  const style = async (name, look, group) => {
    await p.click('Servidores');
    await p.click('Opciones de ' + name);
    await p.click('Nombre, aspecto y grupo…');
    await p.wait(300);
    await p.click(`css:.looks label:nth-child(${look})`);
    await p.type('css:#grupo', group);
    await p.click('Guardar');
    await p.until(`!document.querySelector('.dialog')`, 'guardado');
  };
  await crear(p, 'Mundo de los viernes', { flame: 'alma', land: 'nieve' });
  await crear(p, 'Mineral y vapor', { flame: 'lavanda', land: 'cueva', kind: 'Fabric', version: '26.3' });
  await p.click('Mods');
  for (const name of ['Create', 'Lithium', 'Sodium']) {
    if (name !== 'Create') await p.click('Añadir');
    await p.type('css:#buscar', name);
    await p.until(`document.querySelectorAll('.hit').length === 1 && document.querySelector('.hit').innerText.includes('${name}')`, name);
    await p.click('css:.hit');
    await p.until(`!document.querySelector('.dialog .btn-main').disabled`, 'se puede añadir');
    await p.wait(250);
    if (name === 'Create') await big('150-ficha');
    await p.click('css:.dialog .btn-main');
    await p.until(`!document.querySelector('.dialog')`, name + ' añadido');
  }
  await p.click('Instalados');
  await big('151-mods');
  await crear(p, 'Pruebas de Nico', { flame: 'sol', land: 'desierto' });
  await style('Mundo de los viernes', 4, 'Con los de siempre');
  await style('Mineral y vapor', 13, 'Con los de siempre');
  await p.click('Mundo de los viernes');
  await encender(p);
  const address = await puerto(p), people = [];
  for (const n of ['Marta', 'Nico', 'Steve']) people.push(await jugar(address, n));
  await p.text('Steve');
  await p.wait(900);
  await big('152-jugando');
  await p.click('Servidores');
  await p.wait(300);
  await big('153-servidores');
  people.forEach(s => s.destroy());
  await p.click('Entrar con un código');
  await big('154-entrar');
  ok(true, 'capturas');
});
