// The phone game's page carries the original-game note's placeholder (paintSrcBadge in app.js
// paints into the first [data-src-badge] it finds, which only the desktop page had), and asks
// for it when the page lands, like the desktop page does.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const phone = fs.readFileSync(path.join(__dirname, '../ui/phone.js'), 'utf8');
const slice = (a, b) => phone.slice(phone.indexOf(a), phone.indexOf(b, phone.indexOf(a)));

const esc = (x) => String(x ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

function pageContext(extra = {}) {
  const c = vm.createContext(Object.assign({
    S: { libs: [], account: null },
    P: {},
    window: {},
    el: { gp: {} },
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (m, k) => (k in v ? v[k] : m)),
    esc,
    img: () => '',
    pageArt: () => '',
    coverBox: () => 'COVER',
    coverUrl: () => '',
    shownFirst: (s) => s,
    conDot: () => '',
    conName: () => '',
    GENRES: {},
    verPillPh: () => '',
    fmtN: String,
    sizeOf: () => '',
    freeLine: () => '',
    verText: String,
    tagsOf: () => [],
    moreLike: () => [],
    htmlFill: (s) => s,
    devName: () => '',
    date: String,
    soonNoteText: () => '',
    copyBox: () => '',
    playBox: () => '',
    achBox: () => '',
    gameAbout: () => '',
    revSection: () => '',
    pageRows: () => '',
    secHead: (s) => s,
    card: () => '',
    ic: () => '',
    stateOf: () => 'get',
    jobOf: () => null,
    isSaved: () => false,
    ring: () => '',
    pct: () => 0,
    jobText: () => '',
    OS_NAME: {},
    pcWhere: () => '',
    segBarHTML: () => 'SEGBAR',
    srcTwinId: () => '',
  }, extra));
  vm.runInContext(slice('  function ctaHTML(a)', '  // Where a rectangle sits'), c);
  return c;
}

test("the phone game page has the original-game note's placeholder above the main button", () => {
  const c = pageContext();
  const html = c.gameHTML({ id: 'game-1', name: 'Some Game', players: 0, downloads: 0 });
  const at = html.indexOf('data-src-badge="game-1"');
  assert.ok(at >= 0, html);
  assert.ok(at < html.indexOf('ph-cta'), html);
});

test('landing on the phone game page asks for the original-game note', () => {
  const asked = [];
  const c = pageContext({
    loadReadme: () => {},
    sharpen: () => {},
    $: () => null,
    paintSrcBadge: (id) => asked.push(id),
  });
  vm.runInContext(slice('  function pageReady(a)', '  function openGame('), c);
  c.pageReady({ id: 'game-1' });
  assert.deepEqual(asked, ['game-1']);
});

// installSegments (app.js): the recomp download, the original game's download when its job is
// there, and the unpacking after the recomp's bytes.
const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');
const topFn = (name) => app.match(new RegExp(`^(async )?function ${name}\\([^]*?^}`, 'm'))[0];
const topConst = (name) => app.match(new RegExp(`^const ${name} = .*$`, 'm'))[0];

function segContext() {
  const c = vm.createContext({});
  vm.runInContext(topConst('pct') + '\n' + topFn('installSegments'), c);
  return c;
}

// Copied into this realm's values, so deepEqual compares the items, not the Array types.
const plain = (v) => JSON.parse(JSON.stringify(v));
const keysOf = (segs) => plain(segs.map((s) => s.key));
const pctsOf = (segs) => plain(segs.map((s) => s.pct));

test('a recomp downloading alone has its download and an unpacking part not yet started', () => {
  const segs = segContext().installSegments({ phase: 'download', done: 50, total: 100 }, null);
  assert.deepEqual(keysOf(segs), ['recomp', 'unpack']);
  assert.deepEqual(pctsOf(segs), [50, 0]);
  assert.equal(segs[0].done, false);
  assert.equal(segs[1].indet, true);
});

test('a recomp past its download with its original game quarter down fills recomp and unpacking', () => {
  const segs = segContext().installSegments(
    { phase: 'verify', done: 100, total: 100 },
    { phase: 'download', done: 25, total: 100 });
  assert.deepEqual(keysOf(segs), ['recomp', 'original', 'unpack']);
  assert.deepEqual(pctsOf(segs), [100, 25, 100]);
  assert.deepEqual(plain(segs.map((s) => s.done)), [true, false, true]);
});

test('both downloads finished while the recomp unpacks leave every part done', () => {
  const segs = segContext().installSegments(
    { phase: 'unpack', step: 'place', done: 100, total: 200 },
    { phase: 'download', done: 50, total: 50 });
  assert.deepEqual(pctsOf(segs), [100, 100, 100]);
  assert.deepEqual(plain(segs.map((s) => s.done)), [true, true, true]);
  assert.deepEqual(plain(segs.map((s) => s.indet)), [false, false, false]);
});

test('no job means no segments', () => {
  const c = segContext();
  assert.deepEqual(plain(c.installSegments(null, null)), []);
  assert.deepEqual(plain(c.installSegments(undefined, undefined)), []);
});

test('segment widths follow the known sizes, and an unsized part takes their average', () => {
  const segs = segContext().installSegments(
    { phase: 'download', done: 50, total: 100 },
    { phase: 'download', done: 75, total: 300 });
  assert.deepEqual(plain(segs.map((s) => s.weight)), [100, 300, 200]);
});

test('a recomp whose job is gone beside its downloading original game reads as finished', () => {
  const segs = segContext().installSegments(null, { phase: 'download', done: 1, total: 4 });
  assert.deepEqual(keysOf(segs), ['recomp', 'original', 'unpack']);
  assert.deepEqual(pctsOf(segs), [100, 25, 100]);
});

test('a paused recomp keeps its downloaded share and is not done', () => {
  const segs = segContext().installSegments({ phase: 'paused', done: 1, total: 4 }, null);
  assert.equal(segs[0].pct, 25);
  assert.equal(segs[0].done, false);
  assert.equal(segs[0].indet, false);
});

// The recomp -> original game link (S.twinOf), set when the confirmed copy starts downloading.
function installContext() {
  const calls = { invoke: [] };
  const c = vm.createContext({
    S: { library: {}, jobs: {}, settings: { ui: {} } },
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]),
    invoke: async (cmd, args) => {
      calls.invoke.push({ cmd, args });
      if (cmd === 'source_options') return [{ index: 0, sites: 1, hosts: [{ host: 'h.example' }] }];
      return null;
    },
    toast: () => {},
    fail: () => {},
    dlArgs: () => {},
    srcTwinReset: () => {},
    render: () => {},
  });
  vm.runInContext(topFn('pickSourceOption') + '\n' + topFn('startSourceInstall') + topFn('dlMoving') + topFn('holdDl') + topFn('startDl'), c);
  return { c, calls };
}

test('starting a confirmed original game records which recomp it belongs to', async () => {
  const { c } = installContext();
  await c.startSourceInstall('src-1', 'recomp-1');
  assert.deepEqual(plain(c.S.twinOf), { 'src-1': 'recomp-1' });
});

test('starting a source game on its own records no link', async () => {
  const { c } = installContext();
  await c.startSourceInstall('src-1');
  assert.equal(c.S.twinOf, undefined);
});

// Even a perfect score on the original game's own name still asks first: the core sends no
// exact-match flag (100 is a word share, so a subset title scores it too), and a name alone
// never starts the download.
test('a perfect-score candidate still needs the player to confirm', async () => {
  const hits = [{ id: 'src-1', name: 'X Game', source: 'One', score: 100, field: 'game', query: 'X Game' }];
  const calls = { ask: 0, started: [] };
  const c = vm.createContext({
    S: { library: {}, jobs: {}, settings: { ui: {} } },
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]),
    esc: String,
    byId: (id) => (id === 'recomp-1' ? { id: 'recomp-1', name: 'X Recomp' } : null),
    invoke: async (cmd) => (cmd === 'source_candidates' ? hits : null),
    ask: async (title, text, buttons) => { calls.ask++; return buttons[0].v; },
    startSourceInstall: async (id, recompId) => { calls.started.push([id, recompId]); },
  });
  vm.runInContext(topFn('sourceCandidates') + '\n' + topFn('offerSourceTwin'), c);
  assert.equal(await c.offerSourceTwin('recomp-1'), true);
  assert.equal(calls.ask, 1);
  assert.deepEqual(calls.started, [['src-1', 'recomp-1']]);
});

