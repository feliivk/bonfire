// A cada ancho: nada se sale de la ventana, ningún botón se parte ni se corta.
export const medir = `(() => {
  const bad = [], w = innerWidth, stage = document.querySelector('.stage');
  if (document.documentElement.scrollWidth > w) bad.push('la página mide ' + document.documentElement.scrollWidth);
  if (stage.scrollWidth > stage.clientWidth) bad.push('.stage se sale ' + (stage.scrollWidth - stage.clientWidth));
  const name = e => e.tagName.toLowerCase() + (e.className ? '.' + String(e.className).replace(/ /g, '.') : '') + ' «' + (e.innerText || e.value || '').slice(0, 30) + '»';
  for (const e of document.querySelectorAll('button, .btn, .segments span')) {
    if (!e.getClientRects().length || e.matches('.person, .place, .tile-open, .hit, .mod-open')) continue;
    const lines = new Set(), walk = document.createTreeWalker(e, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      const p = walk.currentNode.parentElement.getBoundingClientRect();
      if (p.width <= 1 || !walk.currentNode.data.trim()) continue;
      const range = document.createRange(); range.selectNodeContents(walk.currentNode);
      for (const r of range.getClientRects()) if (r.width > 1) lines.add(Math.round((r.top + r.height / 2) / 14));
    }
    if (lines.size > 1) bad.push('dos líneas: ' + name(e));
    if (e.scrollWidth > e.clientWidth + 1) bad.push('texto cortado: ' + name(e));
  }
  for (const e of document.querySelectorAll('.segments')) if (e.scrollWidth > e.clientWidth + 1) bad.push('opciones cortadas: ' + name(e));
  const clip = e => { for (let q = e.parentElement; q && q !== stage; q = q.parentElement) if (/auto|scroll|hidden/.test(getComputedStyle(q).overflowX)) return true; };
  for (const e of stage.querySelectorAll('*')) {
    const r = e.getBoundingClientRect();
    if (r.width && r.right > w + 1 && !clip(e)) { bad.push('se sale por la derecha: ' + name(e)); break; }
  }
  for (const d of document.querySelectorAll('dialog[open], .menu')) {
    const r = d.getBoundingClientRect();
    if (r.left < 0 || r.right > w + 1 || d.scrollWidth > d.clientWidth + 1) bad.push('no cabe a lo ancho: ' + name(d));
    if (r.top < 0 || r.bottom > innerHeight + 1) bad.push('no cabe a lo alto: ' + name(d));
  }
  return bad;
})()`;
// Cada texto e icono a la vista contra el fondo que de verdad tiene detrás.
const contrast = `(() => {
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  const rgba = c => { ctx.clearRect(0, 0, 1, 1); ctx.fillStyle = c; ctx.fillRect(0, 0, 1, 1); return [...ctx.getImageData(0, 0, 1, 1).data].map((v, i) => i < 3 ? v : v / 255); };
  const over = (a, b) => [0, 1, 2].map(i => a[i] * a[3] + b[i] * (1 - a[3])).concat(1);
  const lum = c => { const [r, g, b] = c.map(v => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((m, n) => n - m); return (x + 0.05) / (y + 0.05); };
  const back = e => {
    const stack = [];
    for (let q = e; q; q = q.parentElement) {
      if (q.matches('.camp, .den')) { stack.push(rgba(getComputedStyle(document.documentElement).getPropertyValue('--color-paper-2'))); break; }
      const c = rgba(getComputedStyle(q).backgroundColor);
      if (c[3] > 0) stack.push(c);
      if (c[3] === 1) break;
    }
    return stack.filter(c => c[3] > 0).reduceRight((under, c) => over(c, under), [0, 0, 0, 1]);
  };
  const seen = new Map();
  for (const e of document.querySelectorAll('body *')) {
    const text = [...e.childNodes].some(n => n.nodeType === 3 && n.data.trim()), icon = e.matches('.icon');
    if (!text && !icon || !e.getClientRects().length || !e.checkVisibility({ visibilityProperty: true, opacityProperty: true })) continue;
    if (/reb[u]ilt/.test(e.textContent)) continue; // el aviso de Dioxus, que no es nuestro
    const box = e.getBoundingClientRect(), s = getComputedStyle(e);
    if (box.width <= 1 || e.closest('option, script, style, :disabled, [data-away]') || e.closest('label, .option')?.querySelector(':disabled')) continue;
    let alpha = 1; for (let q = e; q; q = q.parentElement) alpha *= +getComputedStyle(q).opacity;
    let bg = back(e);
    // El color de lo elegido está en el hermano que va antes.
    const fg = rgba(s.color); fg[3] *= alpha;
    const size = parseFloat(s.fontSize), large = icon || size >= 24 || size >= 18.66 && +s.fontWeight >= 700;
    const r = ratio(over(fg, bg), bg), key = (e.className || e.tagName) + '|' + s.color + '|' + bg;
    if (!seen.has(key)) seen.set(key, { r: +r.toFixed(2), min: large ? 3 : 4.5, what: (e.className || e.tagName) + ' «' + e.textContent.trim().slice(0, 24) + '»' });
  }
  const all = [...seen.values()].sort((a, b) => a.r / a.min - b.r / b.min);
  return { count: all.length, lowest: all[0], bad: all.filter(x => x.r < x.min) };
})()`;
/** Que cada texto se lea sobre su fondo. */
export const contraste = (p, ok) => async page => {
  const c = await p.js(contrast);
  ok(!c.bad.length, page + ' sin contraste: ' + c.bad.slice(0, 5).map(x => x.what + ' ' + x.r).join(' · '));
  console.log(`contraste en ${page}: ${c.count} parejas, la peor ${c.lowest.r} de ${c.lowest.min} (${c.lowest.what})`);
};
// Los colores que cambian con el fuego o al pasar el ratón.
const pairs = `(() => {
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true }), probe = document.body.appendChild(document.createElement('i'));
  probe.style.setProperty('transition', 'none', 'important');
  const rgb = c => { probe.style.color = c; ctx.clearRect(0, 0, 1, 1); ctx.fillStyle = getComputedStyle(probe).color; ctx.fillRect(0, 0, 1, 1); return [...ctx.getImageData(0, 0, 1, 1).data].slice(0, 3); };
  const lum = c => { const [r, g, b] = c.map(v => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const ratio = (a, b) => { const [x, y] = [lum(rgb(a)), lum(rgb(b))].sort((m, n) => n - m); return +((x + 0.05) / (y + 0.05)).toFixed(2); };
  const v = n => 'var(--color-' + n + ')', mix = (a, b, n) => 'color-mix(in oklch, ' + v(a) + ', ' + v(b) + ' ' + n + '%)', out = [];
  const need = (name, a, b, min) => out.push([name, ratio(a, b), min]);
  for (const f of ['brasa', 'sol', 'musgo', 'alma', 'lavanda', 'cereza']) {
    need('botón ' + f, v('on-accent'), v(f), 4.5); need('botón ' + f + ' con ratón', v('on-accent'), mix(f, 'ink', 22), 4.5);
    need('raya ' + f, v(f), v('paper'), 3); need('orden escrita ' + f, v(f), v('night'), 4.5);
    need('interruptor ' + f, v('night'), v(f), 3);
  }
  for (const p of ['paper', 'paper-2', 'paper-3', 'night', 'error-paper']) { need('foco en ' + p, v('focus'), v(p), 3); need('texto en ' + p, v('ink'), v(p), 4.5); need('secundario en ' + p, v('ink-2'), v(p), 4.5); }
  for (const p of ['paper', 'paper-2', 'night']) { need('apagado en ' + p, v('muted'), v(p), 4.5); need('error en ' + p, v('error'), v(p), 4.5); }
  need('borrar', v('error'), v('paper-3'), 4.5); need('borrar con ratón', v('error'), mix('paper-3', 'ink', 9), 4.5); need('botón con ratón', v('ink'), mix('paper-3', 'ink', 9), 4.5);
  need('borde de campo', v('rule-2'), v('paper'), 3); need('borde de campo en panel', v('rule-2'), v('paper-2'), 3); need('interruptor apagado', v('rule-2'), v('paper'), 3); need('su botón', v('night'), v('rule-2'), 3);
  need('icono de error', v('error'), v('error-paper'), 3); need('icono de aviso', v('warn'), v('paper-2'), 3);
  probe.remove();
  return out;
})()`;
export const paleta = async (p, ok) => {
  const all = await p.js(pairs), bad = all.filter(([, r, min]) => r < min);
  ok(!bad.length, 'colores sin contraste: ' + bad.map(b => b.join(' ')).join(' · '));
  console.log('paleta: ' + all.length + ' parejas; las más justas: ' + all.sort((a, b) => a[1] / a[2] - b[1] / b[2]).slice(0, 4).map(b => b[0] + ' ' + b[1] + ' de ' + b[2]).join(', '));
};
/** Mide la página a siete anchos y, si se piden, hace capturas. */
export const widths = [320, 375, 414, 768, 1180, 1680, 2400];
export const anchos = (p, ok) => async (page, shots = []) => {
  for (const w of widths) {
    await p.resize(w, w > 1500 ? 1000 : 740);
    const bad = await p.js(medir);
    ok(!bad.length, `${page} a ${w}: ${bad.slice(0, 4).join(' · ')}`);
    if (shots.includes(w)) await p.shot(`120-${page}-${w}`, { full: w < 700 });
  }
  await p.resize(1180, 740);
  await contraste(p, ok)(page);
};
