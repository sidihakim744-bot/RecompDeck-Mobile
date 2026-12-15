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
    speakIdOf: (id) => id,
    srcTwinsKnown: () => [],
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

// The Download chain (opts.chain): the original game downloads first, so its segment comes
// first and the recomp's is at 0 — not done, as it reads outside a chain. Ported from the
// PC launcher's install-segments tests, over the same installSegments on the phone.
test('in a chain, the downloading original game is first and the recomp is at 0, not done', () => {
  const segs = segContext().installSegments(null, { phase: 'download', done: 1, total: 4 }, { chain: true });
  assert.deepEqual(keysOf(segs), ['original', 'recomp', 'unpack']);
  assert.deepEqual(pctsOf(segs), [25, 0, 0]);
  assert.equal(segs[0].done, false);
  assert.equal(segs[1].done, false);
  assert.equal(segs[1].indet, true);
});

test('in a chain between the copy and the recomp, the original is done and the recomp has not started', () => {
  const segs = segContext().installSegments(null, null, { chain: true, originalDone: true });
  assert.deepEqual(keysOf(segs), ['original', 'recomp', 'unpack']);
  assert.deepEqual(pctsOf(segs), [100, 0, 0]);
});

test('in a chain, both jobs keep the original first', () => {
  const segs = segContext().installSegments(
    { phase: 'download', done: 50, total: 100 },
    { phase: 'download', done: 100, total: 100 },
    { chain: true });
  assert.deepEqual(keysOf(segs), ['original', 'recomp', 'unpack']);
  assert.deepEqual(pctsOf(segs), [100, 50, 0]);
});

test('without opts.chain the old order is unchanged, even when a chain is reported done', () => {
  const segs = segContext().installSegments(null, { phase: 'download', done: 1, total: 4 }, { originalDone: true });
  assert.deepEqual(keysOf(segs), ['recomp', 'original', 'unpack']);
  assert.deepEqual(pctsOf(segs), [100, 25, 100]);
});

// segChainOpts (app.js): the chain while it runs, then read back from the pair itself.
function chainOptsContext(S) {
  const c = vm.createContext({ S });
  vm.runInContext(topConst('srcTwinId') + '\n' + topFn('segChainOpts'), c);
  return c;
}

test('segChainOpts follows an active chain, done only once the copy is', () => {
  const c = chainOptsContext({ twinChain: { recomp1: { sourceId: 'src1' } }, library: {}, twinOf: {} });
  assert.deepEqual(plain(c.segChainOpts('recomp1')), { chain: true, originalDone: false });
  c.S.twinChain.recomp1.copyDone = true;
  assert.deepEqual(plain(c.segChainOpts('recomp1')), { chain: true, originalDone: true });
});

test('segChainOpts reads the chain back once the copy is in and the recomp is not', () => {
  const c = chainOptsContext({ library: { src1: {} }, twinOf: { src1: 'recomp1' } });
  assert.deepEqual(plain(c.segChainOpts('recomp1')), { chain: true, originalDone: true });
  c.S.library.recomp1 = {};
  assert.equal(c.segChainOpts('recomp1'), null);
});

test('segChainOpts is null with no chain, so the usual order stays', () => {
  const c = chainOptsContext({ library: {}, twinOf: {} });
  assert.equal(c.segChainOpts('recomp1'), null);
});

// The phone's segmented bar in a chain: segBarHTML passes segChainOpts through, so the bar
// reads Original | Recomp | Unpack and ticks follow the copy's job (data-twin).
function phoneSegContext(S, jobs) {
  const c = vm.createContext({
    S,
    t: (s) => s,
    esc,
    jobOf: (id) => jobs[id] || null,
    installSegments: segContext().installSegments,
  });
  vm.runInContext(slice('  const srcTwinId', '  function dlRow('), c);
  vm.runInContext(topFn('segChainOpts'), c);
  return c;
}

test("the phone's bar in a chain puts the original first with the recomp at 0, ticking on the copy", () => {
  const S = { twinOf: { src1: 'recomp1' }, twinChain: { recomp1: { sourceId: 'src1' } }, library: {}, jobs: {}, paused: {} };
  const c = phoneSegContext(S, { src1: { phase: 'download', done: 1, total: 4 } });
  const html = c.segBarHTML('recomp1');
  assert.match(html, /data-twin="src1"/);
  assert.match(html, /aria-label="Original Game 25% · Recomp 0% · Unpack &amp; Set Up 0%"/);
});

test("the phone's bar outside a chain keeps recomp first and done beside its copy", () => {
  const S = { twinOf: { src1: 'recomp1' }, library: {}, jobs: {}, paused: {} };
  const c = phoneSegContext(S, { src1: { phase: 'download', done: 1, total: 4 } });
  const html = c.segBarHTML('recomp1');
  assert.match(html, /aria-label="Recomp 100% · Original Game 25% · Unpack &amp; Set Up 100%"/);
});

// The phone game page's main button: Download when a search has already found a copy
// (SRC_TWIN via srcTwinsKnown), saved or not — the desktop rule. Otherwise Install.
test('the phone main button is Download (dl-game) when copies are known and the game is saved', () => {
  const c = pageContext({ srcTwinsKnown: () => [{ id: 'src1' }], isSaved: () => true, sizeOf: () => '1 GB' });
  const html = c.ctaHTML({ id: 'game-1', name: 'Some Game' });
  assert.match(html, /data-act="dl-game" data-id="game-1"/);
  assert.match(html, /Download · 1 GB/);
});

test('without known copies the phone main button stays Install', () => {
  const c = pageContext({ srcTwinsKnown: () => [], isSaved: () => true });
  const html = c.ctaHTML({ id: 'game-1', name: 'Some Game' });
  assert.match(html, /data-act="install" data-id="game-1"/);
  assert.match(html, /Install/);
  assert.doesNotMatch(html, /dl-game/);
});

test('not saved yet, with copies known, the phone main button is already Download', () => {
  const c = pageContext({ srcTwinsKnown: () => [{ id: 'src1' }], isSaved: () => false, sizeOf: () => '1 GB' });
  const html = c.ctaHTML({ id: 'game-1', name: 'Some Game' });
  assert.match(html, /data-act="dl-game" data-id="game-1"/);
  assert.match(html, /Download · 1 GB/);
  assert.doesNotMatch(html, /data-act="install"/);
});

test('not saved and without known copies, the phone main button stays Install', () => {
  const c = pageContext({ srcTwinsKnown: () => [], isSaved: () => false });
  const html = c.ctaHTML({ id: 'game-1', name: 'Some Game' });
  assert.match(html, /data-act="install" data-id="game-1"/);
  assert.doesNotMatch(html, /dl-game/);
});

test('a source game keeps its direct Install on the phone too', () => {
  const c = pageContext({ srcTwinsKnown: () => [{ id: 'src1' }], isSaved: () => true });
  const html = c.ctaHTML({ id: 'game-1', name: 'Some Game', source: true });
  assert.match(html, /data-act="install" data-id="game-1"/);
  assert.doesNotMatch(html, /dl-game/);
});

// While the chain's copy downloads, the page's bar, words, ring and Cancel follow the copy.
test("in a chain, the phone page's cancel and ring follow the copy's job", () => {
  const c = pageContext({
    stateOf: () => 'busy',
    speakIdOf: () => 'src1',
    jobOf: (id) => (id === 'src1' ? { phase: 'download', done: 1, total: 4 } : null),
    jobText: (id) => `text of ${id}`,
    ring: (id) => `RING ${id}`,
  });
  const html = c.ctaHTML({ id: 'recomp1', name: 'Some Game' });
  assert.match(html, /data-act="cancel" data-id="src1"/);
  assert.match(html, /data-pt="src1"/);
  assert.match(html, /RING src1/);
  assert.match(html, /text of src1/);
  assert.doesNotMatch(html, /data-act="cancel" data-id="recomp1"/);
});

test("in a chain, the phone page's resume follows the paused copy", () => {
  const c = pageContext({
    stateOf: () => 'paused',
    speakIdOf: () => 'src1',
  });
  const html = c.ctaHTML({ id: 'recomp1', name: 'Some Game' });
  assert.match(html, /data-act="resume" data-id="src1"/);
  assert.match(html, /data-act="cancel" data-id="src1"/);
});

// The source note is a line of information only: no button (the main button is Download now).
test('the source note has no button of its own', () => {
  const c = vm.createContext({ t: (s) => s, esc, DISC_S: '' });
  vm.runInContext(topFn('srcNoteHtml'), c);
  const html = c.srcNoteHtml('recomp1', [{ name: 'X Game' }, { name: 'Y Game' }]);
  assert.match(html, /Original game available/);
  assert.match(html, /\+1/);
  assert.doesNotMatch(html, /<button/);
});

test("on the phone the source note carries the best copy's console badge", () => {
  const c = vm.createContext({
    t: (s) => s, esc, DISC_S: '',
    originName: (code) => ({ genesis: 'Genesis' })[code] || code,
    document: { body: { classList: { contains: (k) => k === 'phone-on' } } },
  });
  vm.runInContext(topFn('srcNoteHtml'), c);
  const html = c.srcNoteHtml('recomp1', [{ name: 'Gunstar Heroes', console: 'genesis' }]);
  assert.match(html, /<span class="ph-tag">Genesis<\/span>/);
});

test('the source note shows no console badge off the phone or without a console', () => {
  const c = vm.createContext({
    t: (s) => s, esc, DISC_S: '',
    originName: (code) => code,
    document: { body: { classList: { contains: () => false } } },
  });
  vm.runInContext(topFn('srcNoteHtml'), c);
  assert.doesNotMatch(c.srcNoteHtml('recomp1', [{ name: 'Gunstar Heroes', console: 'genesis' }]), /ph-tag/);
  assert.doesNotMatch(c.srcNoteHtml('recomp1', [{ name: 'Gunstar Heroes', console: null }]), /ph-tag/);
});
