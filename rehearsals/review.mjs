// At each width: nothing goes outside the window, no button splits or gets cut off.
export const measure = `(() => {
  const bad = [], w = innerWidth, stage = document.querySelector('.stage');
  if (document.documentElement.scrollWidth > w) bad.push('the page measures ' + document.documentElement.scrollWidth);
  if (stage.scrollWidth > stage.clientWidth) bad.push('.stage sticks out ' + (stage.scrollWidth - stage.clientWidth));
  const name = e => e.tagName.toLowerCase() + (e.className ? '.' + String(e.className).replace(/ /g, '.') : '') + ' “' + (e.innerText || e.value || '').slice(0, 30) + '”';
  for (const e of document.querySelectorAll('button, .btn, .segments span')) {
    if (!e.getClientRects().length || e.matches('.person, .place, .tile-open, .hit, .mod-open')) continue;
    const lines = new Set(), walk = document.createTreeWalker(e, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) {
      const p = walk.currentNode.parentElement.getBoundingClientRect();
      if (p.width <= 1 || !walk.currentNode.data.trim()) continue;
      const range = document.createRange(); range.selectNodeContents(walk.currentNode);
      for (const r of range.getClientRects()) if (r.width > 1) lines.add(Math.round((r.top + r.height / 2) / 14));
    }
    if (lines.size > 1) bad.push('two lines: ' + name(e));
    if (e.scrollWidth > e.clientWidth + 1) bad.push('text cut off: ' + name(e));
  }
  for (const e of document.querySelectorAll('.segments')) if (e.scrollWidth > e.clientWidth + 1) bad.push('options cut off: ' + name(e));
  const clip = e => { for (let q = e.parentElement; q && q !== stage; q = q.parentElement) if (/auto|scroll|hidden/.test(getComputedStyle(q).overflowX)) return true; };
  for (const e of stage.querySelectorAll('*')) {
    const r = e.getBoundingClientRect();
    if (r.width && r.right > w + 1 && !clip(e)) { bad.push('sticks out on the right: ' + name(e)); break; }
  }
  for (const d of document.querySelectorAll('dialog[open], .menu')) {
    const r = d.getBoundingClientRect();
    if (r.left < 0 || r.right > w + 1 || d.scrollWidth > d.clientWidth + 1) bad.push('does not fit in width: ' + name(d));
    if (r.top < 0 || r.bottom > innerHeight + 1) bad.push('does not fit in height: ' + name(d));
  }
  return bad;
})()`;
// Each visible text and icon against the background it really has behind it.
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
    if (/reb[u]ilt/.test(e.textContent)) continue; // Dioxus' own notice, which is not ours
    const box = e.getBoundingClientRect(), s = getComputedStyle(e);
    if (box.width <= 1 || e.closest('option, script, style, :disabled, [data-away]') || e.closest('label, .option')?.querySelector(':disabled')) continue;
    let alpha = 1; for (let q = e; q; q = q.parentElement) alpha *= +getComputedStyle(q).opacity;
    let bg = back(e);
    // The color of what is chosen is in the sibling that goes before.
    const fg = rgba(s.color); fg[3] *= alpha;
    const size = parseFloat(s.fontSize), large = icon || size >= 24 || size >= 18.66 && +s.fontWeight >= 700;
    const r = ratio(over(fg, bg), bg), key = (e.className || e.tagName) + '|' + s.color + '|' + bg;
    if (!seen.has(key)) seen.set(key, { r: +r.toFixed(2), min: large ? 3 : 4.5, what: (e.className || e.tagName) + ' “' + e.textContent.trim().slice(0, 24) + '”' });
  }
  const all = [...seen.values()].sort((a, b) => a.r / a.min - b.r / b.min);
  return { count: all.length, lowest: all[0], bad: all.filter(x => x.r < x.min) };
})()`;
/** That each text is readable over its background. */
export const checkContrast = (p, ok) => async page => {
  const c = await p.js(contrast);
  ok(!c.bad.length, page + ' without contrast: ' + c.bad.slice(0, 5).map(x => x.what + ' ' + x.r).join(' · '));
  console.log(`contrast in ${page}: ${c.count} pairs, the worst ${c.lowest.r} of ${c.lowest.min} (${c.lowest.what})`);
};
// The colors that change with the fire or on hover.
const pairs = `(() => {
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true }), probe = document.body.appendChild(document.createElement('i'));
  probe.style.setProperty('transition', 'none', 'important');
  const rgb = c => { probe.style.color = c; ctx.clearRect(0, 0, 1, 1); ctx.fillStyle = getComputedStyle(probe).color; ctx.fillRect(0, 0, 1, 1); return [...ctx.getImageData(0, 0, 1, 1).data].slice(0, 3); };
  const lum = c => { const [r, g, b] = c.map(v => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const ratio = (a, b) => { const [x, y] = [lum(rgb(a)), lum(rgb(b))].sort((m, n) => n - m); return +((x + 0.05) / (y + 0.05)).toFixed(2); };
  const v = n => 'var(--color-' + n + ')', mix = (a, b, n) => 'color-mix(in oklch, ' + v(a) + ', ' + v(b) + ' ' + n + '%)', out = [];
  const need = (name, a, b, min) => out.push([name, ratio(a, b), min]);
  for (const f of ['brasa', 'sol', 'musgo', 'alma', 'lavanda', 'cereza']) {
    need('button ' + f, v('on-accent'), v(f), 4.5); need('button ' + f + ' hovered', v('on-accent'), mix(f, 'ink', 22), 4.5);
    need('line ' + f, v(f), v('paper'), 3); need('typed command ' + f, v(f), v('night'), 4.5);
    need('switch ' + f, v('night'), v(f), 3);
  }
  for (const p of ['paper', 'paper-2', 'paper-3', 'night', 'error-paper']) { need('focus on ' + p, v('focus'), v(p), 3); need('text on ' + p, v('ink'), v(p), 4.5); need('secondary on ' + p, v('ink-2'), v(p), 4.5); }
  for (const p of ['paper', 'paper-2', 'night']) { need('muted on ' + p, v('muted'), v(p), 4.5); need('error on ' + p, v('error'), v(p), 4.5); }
  need('delete', v('error'), v('paper-3'), 4.5); need('delete hovered', v('error'), mix('paper-3', 'ink', 9), 4.5); need('button hovered', v('ink'), mix('paper-3', 'ink', 9), 4.5);
  need('field border', v('rule-2'), v('paper'), 3); need('field border on a panel', v('rule-2'), v('paper-2'), 3); need('switch off', v('rule-2'), v('paper'), 3); need('its knob', v('night'), v('rule-2'), 3);
  need('error icon', v('error'), v('error-paper'), 3); need('warning icon', v('warn'), v('paper-2'), 3);
  probe.remove();
  return out;
})()`;
export const checkPalette = async (p, ok) => {
  const all = await p.js(pairs), bad = all.filter(([, r, min]) => r < min);
  ok(!bad.length, 'colors without contrast: ' + bad.map(b => b.join(' ')).join(' · '));
  console.log('palette: ' + all.length + ' pairs; the tightest: ' + all.sort((a, b) => a[1] / a[2] - b[1] / b[2]).slice(0, 4).map(b => b[0] + ' ' + b[1] + ' of ' + b[2]).join(', '));
};
/** Measures the page at seven widths and, if asked, takes screenshots. */
export const widths = [320, 375, 414, 768, 1180, 1680, 2400];
export const checkWidths = (p, ok) => async (page, shots = []) => {
  for (const w of widths) {
    await p.resize(w, w > 1500 ? 1000 : 740);
    const bad = await p.js(measure);
    ok(!bad.length, `${page} at ${w}: ${bad.slice(0, 4).join(' · ')}`);
    if (shots.includes(w)) await p.shot(`120-${page}-${w}`, { full: w < 700 });
  }
  await p.resize(1180, 740);
  await checkContrast(p, ok)(page);
};
