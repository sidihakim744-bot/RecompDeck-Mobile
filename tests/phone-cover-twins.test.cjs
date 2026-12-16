// The phone covers' original-game badge (PC parity, app.js twinsBadgeOf there): the core's
// source_twins map, asked once a session and kept in memory. Until it answers — or if the ask
// fails — no cover says anything; a compatible copy in the sources gets the amber square and
// the console dot, none gets the dimmed chip, and source, Coming Soon, installed, no-original-
// needed and not-needed games stay bare.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', f), 'utf8');
const phone = read('ui/phone.js');
const app = read('ui/app.js');
const css = read('ui/phone.css');
const body = (name) => phone.match(new RegExp(`function ${name}\\([^)]*\\) \\{[^]*?\\n  \\}\\n`))[0];

const COLORS = { psx: '#a90000', other: '#999999' };
function twins(S, opts = {}) {
  return new Function('S', 't', 'esc', 'CONSOLE_COLORS', 'parentId', 'needsCopy', 'invoke', 'soon',
    `let twinsAsk = null;\n${body('twinsLoad')}\n${body('twinsBadgeOf')}\n${body('twinsBadgeHtml')}\n${body('twinsAriaSuffix')}\nreturn { twinsLoad, twinsBadgeOf, twinsBadgeHtml, twinsAriaSuffix };`)(
    S, (s) => s, (s) => String(s), COLORS,
    opts.parentId || ((id) => id), opts.needsCopy || (() => false),
    opts.invoke || (() => Promise.resolve({})), opts.soon || (() => {}));
}
const base = (over = {}) => Object.assign({ twinsMap: {}, library: {}, jobs: {} }, over);
const game = (over = {}) => Object.assign({ id: 'g1', name: 'Game One', game: 'Game' }, over);

test('nothing is said while the map has not loaded', () => {
  for (const map of [undefined, null]) {
    const t = twins(base({ twinsMap: map }));
    assert.equal(t.twinsBadgeOf(game()), null);
    assert.equal(t.twinsBadgeHtml(game()), '');
    assert.equal(t.twinsAriaSuffix(game()), '');
  }
});

test('a compatible copy in the sources badges the cover, amber square and console dot', () => {
  const t = twins(base({ twinsMap: { g1: { console: 'psx', copies: ['x'] } } }));
  assert.deepEqual(t.twinsBadgeOf(game()), { have: true, con: 'psx' });
  const html = t.twinsBadgeHtml(game());
  assert.match(html, /class="ph-twin have"/);
  assert.match(html, /<i class="tw-sq"><\/i>/);
  assert.match(html, /class="tw-dot" style="--c:#a90000"/);
  assert.match(html, /<span class="tw-w">Available<\/span>/);
});

test('the map is read through the parent recomp, and an explicit need stands on its own', () => {
  const t = twins(base({ twinsMap: { parent: { console: 'gc', copies: [] } } }), { parentId: () => 'parent' });
  assert.deepEqual(t.twinsBadgeOf(game({ id: 'parent--1' })), { have: true, con: 'gc' });
  const own = twins(base({ twinsMap: { g1: { console: 'gc', copies: [] } } }));
  assert.deepEqual(own.twinsBadgeOf({ id: 'g1', name: 'G', requires_original_game: true }), { have: true, con: 'gc' });
});

test('no copy in the sources gets the dimmed chip and no console dot', () => {
  const t = twins(base());
  assert.deepEqual(t.twinsBadgeOf(game()), { have: false });
  const html = t.twinsBadgeHtml(game());
  assert.match(html, /class="ph-twin miss"/);
  assert.match(html, /<span class="tw-w">Unavailable<\/span>/);
  assert.doesNotMatch(html, /tw-dot/);
});

test('source, soon, installed, no-original-needed, unnamed and downloading games stay bare', () => {
  const full = { g1: { console: 'psx', copies: ['x'] } };
  const cases = [
    ['a source game', base({ twinsMap: full }), game({ source: 'Steam' })],
    ['a Coming Soon game', base({ twinsMap: full }), game({ soon: true })],
    ['an installed game', base({ twinsMap: full, library: { g1: { id: 'g1' } } }), game()],
    ['no original needed', base({ twinsMap: full }), game({ requires_original_game: false })],
    ['no original named, none declared', base({ twinsMap: full }), { id: 'g1', name: 'G' }],
    ['a download running', base({ twinsMap: full, jobs: { g1: { phase: 'x' } } }), game()],
  ];
  for (const [label, S, a] of cases) {
    const t = twins(S);
    assert.equal(t.twinsBadgeOf(a), null, label);
    assert.equal(t.twinsBadgeHtml(a), '', label);
    assert.equal(t.twinsAriaSuffix(a), '', label);
  }
});

test('above the Easy Setup disc when both are there; mini drops the word for list thumbs', () => {
  const S = base({ twinsMap: { g1: { console: 'other', copies: [] } } });
  assert.match(twins(S, { needsCopy: () => true }).twinsBadgeHtml(game()), /ph-twin have above/);
  assert.doesNotMatch(twins(S).twinsBadgeHtml(game()), /above/);
  assert.match(twins(S).twinsBadgeHtml(game(), true), /ph-twin have mini/);
});

test('the aria suffix names the answer after the game', () => {
  assert.equal(twins(base({ twinsMap: { g1: { console: 'psx', copies: [] } } })).twinsAriaSuffix(game()), ', Original game available');
  assert.equal(twins(base()).twinsAriaSuffix(game()), ', No Original in Your Sources');
});

test('the map is asked once a session, kept in memory, and the screen redraws when it lands', async () => {
  const S = base({ twinsMap: null });
  let asks = 0, redraws = 0;
  const t = twins(S, {
    invoke: (cmd) => { asks++; assert.equal(cmd, 'source_twins'); return Promise.resolve({ g1: { console: 'psx', copies: [] } }); },
    soon: () => { redraws++; },
  });
  await t.twinsLoad();
  await t.twinsLoad();
  assert.equal(asks, 1);
  assert.deepEqual(S.twinsMap, { g1: { console: 'psx', copies: [] } });
  assert.equal(redraws, 1);
});

test('a failed or shapeless ask leaves no badge anywhere and never blocks', async () => {
  for (const invoke of [() => Promise.reject(new Error('no core')), () => Promise.resolve(['x']), () => Promise.resolve(null)]) {
    const S = base({ twinsMap: null });
    const t = twins(S, { invoke });
    await t.twinsLoad();
    assert.equal(S.twinsMap, null);
    assert.equal(t.twinsBadgeHtml(game()), '');
  }
});

test('the hub, catalogue, lists and Big Picture tiles carry the badge and the aria suffix', () => {
  const card = phone.split('\n').find((l) => l.includes('const card = (a, sub) =>'));
  assert.match(card, /aria-label="\$\{esc\(a\.name \+ twinsAriaSuffix\(a\)\)\}"/);
  assert.match(card, /\$\{coverBox\(a\)\}\$\{twinsBadgeHtml\(a\)\}/);
  const lrow = body('lrow');
  assert.match(lrow, /aria-label="\$\{esc\(a\.name \+ twinsAriaSuffix\(a\)\)\}"/);
  assert.match(lrow, /\$\{coverBox\(a\)\}\$\{twinsBadgeHtml\(a, true\)\}/);
  assert.match(phone, /const bpCover = .*aria-label="\$\{esc\(a\.name \+ twinsAriaSuffix\(a\)\)\}"/);
  assert.match(phone, /invoke\('source_twins'\)/);
  assert.match(phone, /window\.phoneTwinsLoad = twinsLoad/);
  assert.match(app, /if \(typeof window !== 'undefined' && typeof window\.phoneTwinsLoad === 'function'\) window\.phoneTwinsLoad\(\);/);
  assert.match(phone, /if \(S\.cat\) twinsLoad\(\);/);
});

test('the badge keeps the deep-console tokens: amber on abyss, dimmed when missing', () => {
  const world = css.slice(css.indexOf('covers: whether the original game'));
  assert.ok(world.length > 0, 'badge rules live in the world layer');
  assert.match(world, /\.ph-twin\{[^}]*background:rgba\(7,19,26,\.85\)/);
  assert.match(world, /\.ph-twin \.tw-sq\{[^}]*background:#E8B84B/);
  assert.match(world, /\.ph-twin\.miss\{[^}]*color:rgba\(241,247,245,\.62\)/);
  assert.match(world, /\.ph-twin\.mini \.tw-w\{display:none\}/);
  assert.match(world, /\.ph-twin\.above\{bottom:36px\}/);
});

test('the badge words are in every language file, identity outside French', () => {
  const dir = path.join(__dirname, '..', 'ui/i18n');
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.json'));
  assert.equal(files.length, 22);
  for (const f of files) {
    const words = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    for (const k of ['Available', 'Unavailable', 'No Original in Your Sources']) assert.ok(k in words, `${f}: ${k}`);
    if (f === 'fr.json' || f === 'fr-CA.json') assert.equal(words.Available, 'Disponible', f);
    else assert.equal(words.Available, 'Available', f);
  }
});
