// The phone's deep-console world: the start-up wall opens at one touch and never loops forever,
// the ember palette keeps its measured contrasts on every theme, and the surfaces (dock, hero,
// game page, copy chooser, first launch) carry the identity without new animation loops.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', f), 'utf8');
const phone = read('ui/phone.js');
const css = read('ui/phone.css');
// Everything the world layer restates lives after this marker; the layout rules above it stay.
const world = css.slice(css.indexOf('The deep-console world'));
const boot = phone.slice(phone.indexOf('function boot()'), phone.indexOf('function endBoot()'));

test('one touch opens the start-up wall at once', () => {
  assert.match(boot, /b\.addEventListener\('pointerdown', \(\) => endBoot\(\), \{ once: true \}\);/);
  assert.match(boot, /class="ph-bootskip">\$\{esc\(t\('Skip'\)\)\}/);
});

test('the wall is brief, and under reduced motion it does not linger at all', () => {
  assert.match(boot, /const least = still\(\) \? 0 : 1250, most = still\(\) \? 1200 : 4500;/);
  assert.match(boot, /if \(P\.booted\) return;/);
  assert.match(world, /#phone\.ph-still \.ph-bootskip,#phone\.ph-lite \.ph-bootskip\{display:none\}/);
});

test('no start-up loop runs forever', () => {
  const start = world.slice(world.indexOf('.ph-boot{background:#07131A'));
  assert.doesNotMatch(start, /infinite/);
  assert.match(start, /\.ph-boot \.glow\{[^}]*animation:ph-glow 2\.2s ease-in-out 2 both\}/);
  assert.match(start, /\.ph-bootbar i\{[^}]*animation:ph-sweep 1\.1s [^;]* 4\}/);
});

// Contrast is worked out from the shipped values, not asserted from a comment.
function luminance(hex) {
  const rgb = [0, 2, 4].map((i) => parseInt(hex.slice(1 + i, 3 + i), 16) / 255)
    .map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
}
const contrast = (a, b) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};
function tokens(selector, base = {}) {
  const at = world.indexOf(selector);
  assert.ok(at >= 0, selector);
  const body = world.slice(at, world.indexOf('}', at));
  const out = { ...base };
  for (const name of ['--bg', '--p2', '--p3', '--fg', '--mut', '--dim', '--acc']) {
    const m = body.match(new RegExp(`${name}:(#[0-9A-Fa-f]{3,6})`));
    if (m) out[name.slice(2)] = m[1].length === 4 ? `#${m[1].slice(1).split('').map((c) => c + c).join('')}` : m[1];
  }
  return out;
}

test('ember and text stay readable on the abyss, on paper and on black', () => {
  // OLED restates only its surfaces over the dark tokens, so it inherits the rest from them.
  const dark = tokens('#phone{--bg:#07131A');
  for (const [selector, base] of [['#phone{--bg:#07131A', {}], ['#phone[data-theme="light"]{--bg:#E8F0ED', {}], ['#phone[data-theme="oled"]{--bg:#000', dark]]) {
    const t = tokens(selector, base);
    assert.ok(contrast(t.acc, t.bg) >= 4.5, `${selector} accent on bg`);
    assert.ok(contrast(t.acc, t.p3) >= 4.5, `${selector} accent on deepest panel`);
    assert.ok(contrast(t.fg, t.bg) >= 4.5, `${selector} text on bg`);
    assert.ok(contrast(t.mut, t.p2) >= 4.5, `${selector} secondary text on panel`);
    assert.ok(contrast(t.dim, t.p2) >= 4.5, `${selector} dim text on panel`);
  }
  assert.ok(contrast('#0A1418', tokens('#phone{--bg:#07131A').acc) >= 4.5, 'ink on the dark ember button');
  assert.ok(contrast('#FFF9F5', tokens('#phone[data-theme="light"]{--bg:#E8F0ED').acc) >= 4.5, 'paper on the light ember button');
});

test('the world surfaces carry the identity', () => {
  assert.match(world, /body \.ph-nav\.ph-glassy\{background:var\(--p1\);border-radius:12px\}/);
  assert.match(world, /\.ph-hero \.ht\{font-size:34px;text-transform:uppercase/);
  assert.match(world, /\.ph-gph\{height:430px\}/);
  assert.match(world, /\.ph-sheet \[data-act="dl-pick"\],\.ph-sheet \[data-act="dl-solo"\]\{background:var\(--p2\);border:1px solid var\(--edge2\);border-radius:12px/);
  assert.match(world, /\.ph-ftsmark\{width:112px;height:112px;display:grid;place-items:center;background:var\(--p1\)/);
});

test('opening motion is one curve at two speeds, staggered no further than 200ms', () => {
  assert.match(world, /\.ph-ind\{transition:transform 220ms var\(--ease\)\}/);
  assert.match(world, /\.ph-sheet>\*:nth-child\(n\+6\)\{animation-delay:200ms\}/);
  assert.match(world, /#phone\.ph-lite \.ph-ui,#phone\.ph-lite \.ph-gp,#phone\.ph-lite \.ph-sp,#phone\.ph-lite \.ph-fts\{background-image:none\}/);
});

test('every corner in the world layer is on the brand scale', () => {
  const radii = [...world.matchAll(/border-radius:([^;}]+)/g)].flatMap((m) => [...m[1].matchAll(/(\d+)px/g)].map((n) => Number(n[1])));
  assert.ok(radii.length >= 8);
  for (const r of radii) assert.ok([0, 2, 3, 4, 6, 8, 12].includes(r), `${r}px is off the brand scale`);
});

test('the Skip word the wall shows is translated in every full language', () => {
  // en-GB holds no dictionary (the English key is the text) and fr-CA falls back to fr (i18n.js BASE).
  const dir = path.join(__dirname, '..', 'ui', 'i18n');
  for (const file of fs.readdirSync(dir).filter((f) => f.endsWith('.json'))) {
    if (file === 'en-GB.json' || file === 'fr-CA.json') continue;
    const dict = JSON.parse(fs.readFileSync(path.join(dir, file), 'utf8'));
    assert.ok(dict.Skip, `${file} has no Skip`);
  }
});
