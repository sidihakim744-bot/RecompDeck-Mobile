// The phone's Download sheet and chain: the game's page Download button opens the copies
// sheet (phoneDownloadGame in phone.js, the desktop chooser's facts over a sheet), a tap
// confirms the copy and starts the chain copy-first (dlPick), cancelling starts nothing,
// and the phone's own install handler leaves a chained copy's end to app.js's chain.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const phone = fs.readFileSync(path.join(__dirname, '../ui/phone.js'), 'utf8');
const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');
const slice = (a, b) => phone.slice(phone.indexOf(a), phone.indexOf(b, phone.indexOf(a)));
const topFn = (name) => app.match(new RegExp(`^(async )?function ${name}\\([^]*?^}`, 'm'))[0];
const esc = (x) => String(x ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const plain = (v) => JSON.parse(JSON.stringify(v));

const APPS = { recomp1: { id: 'recomp1', name: 'X Recomp', version: '1.0', android_size: '1 GB' } };
const CHOICES = [
  { id: 'src1', name: 'X Game', source: 'One', score: 100, query: 'X Game' },
  { id: 'src2', name: 'Y Game', source: 'Two', score: 80 },
];
const OPTIONS = {
  src1: [{ index: 0, sites: 2, hosts: [{ host: 'a.example' }, { host: 'b.example' }], sizeBytes: 2048, recommended: true, needsDebrid: true }],
  src2: [{ index: 0, sites: 1, hosts: [{ host: 'c.example' }], fileSize: '900 MB' }],
};

function sheetContext(over = {}) {
  const calls = { sheets: [], painted: [], toasts: [], install: [], source: [], closed: 0 };
  const S = Object.assign({ library: {}, jobs: {}, paused: {}, dlQ: [], settings: { ui: {} } }, over.S || {});
  const P = {};
  const holder = { candidates: over.candidates || (async () => CHOICES) };
  const c = vm.createContext({
    S, P,
    el: { sheet: {} },
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]),
    esc,
    fmtB: (n) => String(n),
    ic: (n) => `IC:${n}`,
    appOf: (id) => APPS[id] || null,
    ...(over.originName === null ? {} : { originName: over.originName || ((code) => ({ genesis: 'Genesis', ps2: 'PlayStation 2' })[code] || code) }),
    parentId: (id) => id,
    sheetHead: (a) => `HEAD ${a.name}`,
    sheet: (html) => { P.sheet = true; calls.sheets.push(html); },
    closeSheet: () => { P.sheet = false; P.dlGame = ''; P.dlRows = null; calls.closed++; },
    paint: (node, html) => calls.painted.push(html),
    toast: (msg, bad) => calls.toasts.push([msg, bad]),
    sourceCandidates: (id) => holder.candidates(id),
    invoke: over.invoke || (async (cmd, args) => (cmd === 'source_options' ? OPTIONS[args.id] || [] : null)),
    startInstall: async (id) => { calls.install.push(id); },
    startSourceInstall: async (id, recompId) => { calls.source.push([id, recompId]); S.jobs[id] = { id, phase: 'download' }; },
    soon: () => {},
    buzz: () => {},
    refresh: () => {},
  });
  vm.runInContext(topFn('pickSourceOption'), c);
  vm.runInContext(slice('  async function phoneDownloadGame', '  // The README, asked for'), c);
  if (over.withAct) vm.runInContext(slice('  async function act(b)', '  // A switch flips'), c);
  return { c, calls, S, P, holder };
}

test('the sheet shows each copy with the core facts, the recommended mark, Without and Cancel', async () => {
  const { c, calls, S } = sheetContext();
  await c.phoneDownloadGame('recomp1');
  const html = calls.painted.join('\n');
  assert.match(html, /data-act="dl-pick" data-id="recomp1" data-copy="src1"/);
  assert.match(html, /X Game/);
  assert.match(html, /One · 100\/100 · 2 sites · a\.example · b\.example · 2048 · Needs Debrid/);
  assert.match(html, /Recommended/);
  assert.match(html, /data-copy="src2"/);
  assert.match(html, /Two · 80\/100 · 1 sites · c\.example · 900 MB/);
  assert.match(html, /data-act="dl-solo" data-id="recomp1"/);
  assert.match(html, /Without the Original Game/);
  assert.match(html, /data-close="1"/);
  // Opening the sheet alone starts nothing — even at a perfect score.
  assert.deepEqual(calls.source, []);
  assert.deepEqual(calls.install, []);
  assert.equal(S.twinChain, undefined);
});

test('each copy shows its console badge, and a copy with no console read shows none', async () => {
  const { c, calls } = sheetContext({
    candidates: async () => [
      { id: 'src1', name: 'Gunstar Heroes', source: 'One', score: 100, console: 'genesis' },
      { id: 'src2', name: 'Gunstar Heroes (PS2)', source: 'Two', score: 80, console: null },
    ],
  });
  await c.phoneDownloadGame('recomp1');
  const html = calls.painted.join('\n');
  assert.equal(html.split('<span class="ph-tag">Genesis</span>').length - 1, 1);
  assert.doesNotMatch(html, /ph-tag">PlayStation 2/);
});

test('without originName the badge falls back to the canonical console code', async () => {
  const { c, calls } = sheetContext({
    originName: null,
    candidates: async () => [{ id: 'src1', name: 'Gunstar Heroes', source: 'One', score: 100, console: 'genesis' }],
  });
  await c.phoneDownloadGame('recomp1');
  assert.match(calls.painted.join('\n'), /<span class="ph-tag">genesis<\/span>/);
});

test('closing the sheet while the copies load starts nothing', async () => {
  let resolve;
  const { c, calls, S } = sheetContext({ candidates: () => new Promise((r) => { resolve = r; }) });
  const pending = c.phoneDownloadGame('recomp1');
  c.closeSheet();
  resolve(CHOICES);
  await pending;
  assert.deepEqual(calls.painted, []);
  assert.deepEqual(calls.source, []);
  assert.deepEqual(calls.install, []);
  assert.equal(S.twinChain, undefined);
});

test("tapping a copy starts the chain copy-first, and the recomp does not start yet", async () => {
  const { c, calls, S } = sheetContext();
  await c.phoneDownloadGame('recomp1');
  await c.dlPick({ dataset: { id: 'recomp1', copy: 'src1' } });
  assert.deepEqual(calls.source, [['src1', 'recomp1']]);
  assert.deepEqual(calls.install, []);
  assert.deepEqual(plain(S.twinChain), { recomp1: { sourceId: 'src1' } });
});

test('tapping a copy with no download left says so and starts no chain', async () => {
  const { c, calls, S } = sheetContext({ invoke: async () => [] });
  await c.phoneDownloadGame('recomp1');
  await c.dlPick({ dataset: { id: 'recomp1', copy: 'src1' } });
  assert.deepEqual(calls.toasts, [['That game has no download left.', true]]);
  assert.deepEqual(calls.source, []);
  assert.deepEqual(calls.install, []);
  assert.equal(S.twinChain, undefined);
});

test('"Without the Original Game" in the sheet installs the recomp alone', async () => {
  const { c, calls, S } = sheetContext({ withAct: true });
  await c.act({ dataset: { act: 'dl-solo', id: 'recomp1' } });
  assert.equal(calls.closed, 1);
  assert.deepEqual(calls.install, ['recomp1']);
  assert.deepEqual(calls.source, []);
  assert.equal(S.twinChain, undefined);
});

test('the dl-game tap on the page opens the copies sheet', async () => {
  const { c, calls } = sheetContext({ withAct: true });
  await c.act({ dataset: { act: 'dl-game', id: 'recomp1' } });
  assert.match(calls.painted.join('\n'), /data-act="dl-pick"/);
});

test("the phone's install handler leaves a chained copy's end to the chain", () => {
  let handler = null;
  const easy = [];
  const P = { on: true, sheet: false };
  const c = vm.createContext({
    P,
    S: { library: {} },
    buzz: () => {},
    soon: () => {},
    tick: () => {},
    easySheet: (id) => easy.push(id),
    twinChainRecomp: (id) => (id === 'src1' ? 'recomp1' : ''),
    onInstall: (fn) => { handler = fn; },
    setTimeout,
  });
  vm.runInContext(slice('  const phases = {};', "  T.event.listen('game'"), c);
  handler({ payload: { id: 'src1', phase: 'done' } });
  assert.deepEqual(easy, []);
  assert.equal(P.just, undefined);
  handler({ payload: { id: 'other1', phase: 'done' } });
  assert.deepEqual(easy, ['other1']);
  assert.equal(P.just, 'other1');
});
