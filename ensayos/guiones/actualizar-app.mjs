// Que el programa se cambie a sí mismo por uno más nuevo y vuelva a abrirse.
import { createHash, createPrivateKey } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { out, program, run, target } from '../mando.mjs';
import { crear, encender, navegador, state } from '../pasos.mjs';
import { seal } from '../../herramientas/firma.mjs';

// 32 veces el 7. Solo la acepta el ensayo.
const key = createPrivateKey({ key: Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), Buffer.alloc(32, 7)]), format: 'der', type: 'pkcs8' });

// Una carpeta como la que tendría alguien: el programa y, al lado, la novedad.
const home = join(out, 'actualizar-app-programa'), exe = join(home, 'bonfire.exe');
rmSync(home, { recursive: true, force: true });
mkdirSync(join(home, 'examples'), { recursive: true });
copyFileSync(program, exe);
copyFileSync(join(target, 'debug', 'examples', 'falso.exe'), join(home, 'examples', 'falso.exe'));
const mark = Buffer.from('la nueva'), fresh = Buffer.concat([readFileSync(program), mark]);
// Con lo que se cuenta de verdad se ve si cabe.
const notes = readFileSync(join(import.meta.dirname, '../../docs/novedades.md'), 'utf8').split(/^## /m)[1].match(/^- .+$/gm).map(line => line.slice(2));
const notice = (extra = {}, after = {}) => writeFileSync(join(home, 'novedades.json'), JSON.stringify({ ...seal({
  version: '9.9.9', notes, file: 'bonfire-9.9.9.exe', size: fresh.length,
  sha256: createHash('sha256').update(fresh).digest('hex'), ...extra,
}, key), ...after }));
const isNew = () => readFileSync(exe).subarray(-mark.length).equals(mark);

try {
  await run({ exe }, async (p, ok) => {
    await p.resize(1180, 740);
    await p.click('css:.brand');
    await p.text('No hay una versión más nueva');
    await p.wait(350);
    await p.shot('140-al-dia');
    await p.click('Ver el código');
    ok(navegador(p) === 'https://github.com/feliivk/bonfire', 'lleva al código: ' + navegador(p));
    ok(await p.js(`!document.querySelector('.dialog pre')`), 'las licencias no se cargan hasta pedirlas');
    const clock = Date.now();
    await p.click('Licencias de letras, iconos y librerías');
    await p.until(`document.querySelector('.dialog pre')?.innerText.includes('Librerías de Rust')`, 'las licencias');
    console.log('las licencias tardan', Date.now() - clock, 'ms');
    await p.wait(200);
    await p.shot('140-licencias');
    await p.click('Licencias de letras, iconos y librerías');

    // Una que alguien cambió después de firmarla ni se enseña.
    writeFileSync(join(home, 'bonfire-9.9.9.exe'), fresh);
    notice({}, { notes: ['Descárgala de otro sitio.'] });
    await p.click('Buscar otra vez');
    await p.text('No hay una versión más nueva');
    await p.wait(350);
    ok(!await p.js(`document.body.innerText.includes('9.9.9')`), 'sin una firma buena, no hay novedad');

    // Una novedad dañada no toca nada.
    notice({ sha256: '0'.repeat(64) });
    await p.click('Buscar otra vez');
    await p.text('Ya está la versión 9.9.9');
    await p.wait(200);
    await p.shot('141-hay-novedad');
    await p.resize(320, 640);
    await p.wait(300);
    await p.shot('141-hay-novedad-320');
    await p.resize(1180, 740);
    await p.wait(300);
    ok(await p.js(`document.querySelector('.dialog').getBoundingClientRect().bottom - document.querySelector('.dialog .btn-main').getBoundingClientRect().bottom`) >= 16, 'el botón se ve entero y sin tocar el borde');
    ok(await p.js(`(d => d.scrollHeight <= d.clientHeight)(document.querySelector('.dialog'))`), 'solo se desliza la lista de novedades');
    await p.key('Escape', 'Escape', 27);
    await p.until(`!document.querySelector('.dialog')`, 'cerrado');
    await p.click('Actualizar a la 9.9.9');
    await p.until(`document.activeElement.innerText === 'Actualizar'`, 'al abrirlo, el foco está en Actualizar');
    await p.click('css:.dialog .btn-main');
    await p.text('está dañado');
    ok(!isNew(), 'dañada, no se cambia');
    await p.wait(200);
    await p.shot('142-danada');
    const seen = `(() => { const toast = document.querySelector('.dialog .toast'), box = toast.getBoundingClientRect();
      return toast.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2)); })()`;
    ok(await p.js(seen), 'el aviso se ve por encima del diálogo');
    await p.click('css:.dialog .toast .btn');
    await p.gone('está dañado');
    ok(await p.js(`document.querySelector('.dialog').open`), 'cerrar el aviso no cierra el diálogo');
    await p.key('Escape', 'Escape', 27);

    // Llega bien, pero Windows no la deja abrir: vuelve la que había.
    const before = readFileSync(exe), odd = Buffer.from('esto no es un programa');
    writeFileSync(join(home, 'bonfire-9.9.8.exe'), odd);
    notice({ version: '9.9.8', file: 'bonfire-9.9.8.exe', size: odd.length, sha256: createHash('sha256').update(odd).digest('hex') });
    await p.click('css:.brand');
    await p.text('Ya está la versión 9.9.8');
    await p.click('css:.dialog .btn-main');
    await p.follow();
    await p.text('Servidores');
    await p.resize(1180, 740);
    ok(readFileSync(exe).equals(before), 'si la nueva no abre, vuelve la de antes');
    ok(p.log().includes('así que vuelve la que tenías'), 'y lo cuenta');
    await p.wait(300);
    ok(!existsSync(exe + '.viejo') && !existsSync(exe + '.nuevo'), 'sin restos al lado');
    notice();

    // Con un servidor encendido, primero se guarda y se apaga.
    await crear(p, 'Sigue aquí', { flame: 'alma' });
    await encender(p);
    await p.click('css:.brand');
    await p.text('Ya está la versión 9.9.9');
    await p.wait(1200); // vuelve a leer el aviso
    await p.shot('143-con-uno-encendido');
    await p.js(`document.querySelector('.dialog .btn-main').click()`);
    await p.follow();
    await p.text('Servidores');
    await p.resize(1180, 740);
    ok(isNew(), 'ahora es el nuevo');
    await p.wait(1500);
    ok(!existsSync(exe + '.viejo') && !existsSync(exe + '.nuevo'), 'no queda la de antes');
    await p.click('Sigue aquí');
    ok(await p.js(state) === 'Apagado', 'sus servidores siguen: ' + await p.js(state));
    ok(readFileSync(join(p.dir, 'bonfire', 'servidores', 'sigue-aqui', 'servidor', 'ordenes.txt'), 'utf8').includes('stop'), 'se apagó por las buenas');
  });
} finally {
  // El que se abrió solo no es hijo de este guion: se cierra por su ruta.
  const mine = `Get-CimInstance Win32_Process -Filter "Name='bonfire.exe'" | Where-Object { $_.ExecutablePath -eq '${exe}' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }`;
  execFileSync('powershell', ['-NoProfile', '-Command', mine], { stdio: 'ignore' });
}
