// Archivos dañados, y un cierre de golpe con el servidor encendido.
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { out, run } from '../remote.mjs';
import { apagado, crear, encender } from '../steps.mjs';

const dir = join(out, 'danado');
rmSync(dir, { recursive: true, force: true });
for (const d of ['servidores/roto', 'perfiles']) mkdirSync(join(dir, 'bonfire', d), { recursive: true });
writeFileSync(join(dir, 'bonfire/servidores/roto/bonfire.json'), '{ "name": ');
writeFileSync(join(dir, 'bonfire/perfiles/terraria.toml'), 'id = 3');

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.text('Algo no salió bien');
  await p.shot('110-avisos');
  console.log('avisos:', await p.js(`document.querySelector('.notice').innerText`));
  // Un segundo bonfire encuentra esta ventana por su clase.
  const find = `Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string t);'; [W.U]::FindWindowW('BonfireVentana', [NullString]::Value) -ne 0`;
  ok(execFileSync('powershell', ['-NoProfile', '-Command', find]).toString().trim() === 'True', 'la ventana lleva su clase');
  await p.click('Entendido');
  await p.gone('Algo no salió bien');
  await crear(p, 'De golpe', { flame: 'cereza' });
  await encender(p);
  p.app.kill();
  for (let i = 0; i < 100 && !p.ended(); i++) await p.wait(50);
  ok(p.ended(), 'cerrado de golpe');
});

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('De golpe');
  await p.text('Sigue encendido desde la última vez');
  await p.wait(300);
  await p.shot('111-huerfano');
  await p.click('css:.camp-head .btn-main');
  await apagado(p);
  await p.wait(550);
  await encender(p);
  ok(true, 'se vuelve a encender');
  // La ventana falla por dentro. El programa tiene que terminar: si se quedara
  // esperando al servidor, no se podría abrir otro.
  p.js(`(e => { e.src = '/%FF'; })(new Image())`).catch(() => {});
  for (let i = 0; i < 200 && !p.ended(); i++) await p.wait(50);
  ok(p.ended() && p.log().includes('aviso: Algo falló en bonfire.'), 'lo cuenta y termina');
});

// Un dibujo que no existe, como el que puede traer un servidor de otra persona.
const saved = join(dir, 'bonfire/servidores/de-golpe/bonfire.json');
writeFileSync(saved, JSON.stringify({ ...JSON.parse(readFileSync(saved, 'utf8')), icon: { drawing: '../../%FF' } }));

await run({ fresh: false }, async (p, ok) => {
  await p.resize(1180, 740);
  await p.click('De golpe');
  await p.text('Sigue encendido desde la última vez');
  ok(await p.js(`document.querySelector('.camp-title img')?.getAttribute('src').includes('/fuego-')`), 'en su lugar va el fuego');
  await p.until(`document.querySelector('.camp-title img').naturalWidth > 0`, 'y se ve');
  await p.click('css:.camp-head .btn-main');
  await apagado(p);
});
