// The source's kind, the refused source's way in, and the ready-skip on install — the desktop
// (app.js) and the phone (phone.js) alike. Everything here draws the real functions out of the
// two files in a vm, with the core answers as fixtures, like tests/source-candidates.test.cjs
// and tests/mobile-about-settings.test.cjs. The kind helpers, SOURCE_BLOCKED_TEXT and
// sourceErrorText come from app.js for real: the phone reuses them, so the two views can't
// drift apart on the words they show or compare.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');
const phone = fs.readFileSync(path.join(__dirname, '../ui/phone.js'), 'utf8');
const topFn = (name) => app.match(new RegExp(`^(async )?function ${name}\\([^]*?^}`, 'm'))[0];
const topConst = (name) => app.match(new RegExp(`^const ${name} = .*$`, 'm'))[0];
const t = (s) => s;
const tf = (s, values) => s.replace(/\{(\w+)\}/g, (_, k) => values[k]);
const esc = (x) => String(x ?? '');
// Objects made inside the vm carry its realm's prototypes; compare them as plain data.
const plain = (v) => JSON.parse(JSON.stringify(v));

const BLOCKED = "The source's host only answers browsers, so the launcher can't read it. Open that source in your browser and add it from there, or pick another one.";
const SRC_URL = 'https://example.com/list.json';
const KINDS = ['repack', 'preinstalled', 'scene', 'drm-free', 'rom', 'mods', 'catalog', 'mixed'];
const KIND_LABELS = {
  repack: 'Repack', preinstalled: 'Pre-installed', scene: 'Scene Release', 'drm-free': 'DRM-Free',
  rom: 'ROM / Emulation', mods: 'Mods & Updates', catalog: 'Catalog Only', mixed: 'Mixed',
};

// ---------- the kind helpers (app.js, for real) ----------
function kindContext() {
  const c = vm.createContext({ t, esc });
  vm.runInContext(topConst('SOURCE_KINDS') + '\n' + topFn('sourceKindLabel') + '\n' + topFn('sourceKindChip'), c);
  return c;
}

test('the eight kinds have their labels, and an unknown kind has none', () => {
  const c = kindContext();
  for (const kind of KINDS) assert.equal(c.sourceKindLabel(kind), KIND_LABELS[kind]);
  assert.equal(c.sourceKindLabel('nonsense'), '');
  assert.equal(c.sourceKindLabel(null), '');
  assert.equal(c.sourceKindLabel(undefined), '');
});

test('the kind chip renders for a known kind and stays empty otherwise', () => {
  const c = kindContext();
  assert.equal(c.sourceKindChip('repack'), '<span class="tag kind">Repack</span>');
  assert.equal(c.sourceKindChip('nonsense'), '');
  assert.equal(c.sourceKindChip(null), '');
});

test('the phone reuses app.js\'s SOURCE_BLOCKED_TEXT instead of keeping its own copy', () => {
  // One text, so the add field and the phone's add compare the refusal the same way.
  assert.doesNotMatch(phone, /const SOURCE_BLOCKED_TEXT/);
  assert.match(app, /^const SOURCE_BLOCKED_TEXT = /m);
});

// ---------- the desktop settings page, sources section ----------
function settingsContext(sources) {
  const c = vm.createContext({
    sponsAccountOff: () => false,
    S: {
      os: 'windows', settings: { ui: {} }, libs: [], library: {}, owned: {},
      ids: { usage: 'usage-id', stats: 'stats-id' }, setTab: 'sources', view: 'settings', sources,
    },
    t, N_: (s) => s, tc: (s) => s, esc, tf,
    LANGS: [['en', 'English']], systemLang: () => 'en',
    SET_SECTIONS: [['sources', 'Download sources']], SET_ICONS: {}, DL_LIMITS: [0],
    okMark: () => '', portableRow: () => '', geRow: () => '', networkGroup: () => '', selfUpdatesGroup: () => '',
    backdrop: () => '', bar: () => '', region: (s) => s, pageHead: (s) => s,
    homePinned: () => false, ownedGames: () => [], bgMode: () => '', langName: () => 'English',
    svg: () => '', hints: () => '', HEART: '', setClock: () => {},
    setSection: () => {},
    invoke: async () => null,
  });
  c.window = c;
  c.clockRow = () => ''; c.hideNameItem = () => ''; c.monitorPicked = () => ''; c.monitorName = () => '';
  vm.runInContext(
    [topConst('SOURCE_KINDS'), topFn('sourceKindLabel'), topFn('sourceKindChip'),
      topFn('sourceErrorText'), topFn('sourceBlockedPanel'), topFn('pageSettings')].join('\n'),
    c,
  );
  return c;
}

test('the desktop sources rows wear the kind chip and the Classify as… button', () => {
  const c = settingsContext([
    { url: SRC_URL, label: 'Example', games: 3, age: 120, enabled: true, kind: 'repack', kindSource: 'manual' },
    { url: 'https://example.com/other.json', label: '', games: 1, age: null, enabled: true },
  ]);
  const html = c.pageSettings();
  assert.match(html, /<span class="tag kind">Repack<\/span>/);
  assert.match(html, /data-act="source-classify" data-url="https:\/\/example\.com\/list\.json"/);
  // Only the source with a kind wears the chip; the one without keeps its plain name.
  assert.equal((html.match(/tag kind/g) || []).length, 1);
});

test('the desktop refused source\'s panel sits under the add field with its two ways in', () => {
  const c = settingsContext([]);
  c.S.sourceBlocked = { url: SRC_URL, error: 'SOURCE_BLOCKED|' + BLOCKED };
  const html = c.pageSettings();
  assert.match(html, /data-act="source-browser-fetch" data-url="https:\/\/example\.com\/list\.json"/);
  assert.match(html, /data-act="source-paste"/);
  assert.ok(html.includes(BLOCKED));
  // The core's code prefix stays behind the scenes; the words shown are translated.
  assert.doesNotMatch(html, /SOURCE_BLOCKED\|/);
});

test('the blocked panel alone shows the translated refusal, and nothing without one', () => {
  const c = vm.createContext({ S: { sourceBlocked: { url: SRC_URL, error: 'CODE|' + BLOCKED } }, t, esc });
  vm.runInContext(topFn('sourceErrorText') + '\n' + topFn('sourceBlockedPanel'), c);
  const html = c.sourceBlockedPanel();
  assert.match(html, /role="alert"/);
  assert.ok(html.includes(BLOCKED));
  assert.doesNotMatch(html, /CODE\|/);
  c.S.sourceBlocked = undefined;
  assert.equal(c.sourceBlockedPanel(), '');
});

// ---------- the desktop classify dialog ----------
function kindModalContext(source, metaAnswer) {
  const calls = { invoke: [], closed: 0, twin: 0, failed: [] };
  let win = null;
  const c = vm.createContext({
    S: { sources: [source], view: 'settings', setTab: 'sources', settings: { ui: {} } },
    t, esc, tf,
    modal: (html, onClick) => { win = { html, onClick }; return { scrim: true }; },
    invoke: async (cmd, args) => { calls.invoke.push({ cmd, args }); if (cmd === 'source_meta_set') return metaAnswer; return null; },
    srcTwinReset: () => { calls.twin++; },
    setSection: () => {},
    loadCatalog: async () => {},
    fail: (e) => calls.failed.push(e),
  });
  vm.runInContext(topConst('SOURCE_KINDS') + '\n' + topFn('sourceKindLabel') + '\n' + topFn('sourceKindModal'), c);
  return { c, calls, winOf: () => win };
}

test('the classify dialog lists the eight kinds and Automatic, ticking the manual kind', () => {
  const { c, winOf } = kindModalContext({ url: SRC_URL, kind: 'scene', kindSource: 'manual' });
  c.sourceKindModal(SRC_URL);
  const html = winOf().html;
  assert.equal((html.match(/role="radio"/g) || []).length, 9);
  assert.equal((html.match(/aria-checked="true"/g) || []).length, 1);
  const sceneRow = html.match(/<button[^>]*data-kind="scene"[^>]*>[^]*?<\/button>/)[0];
  assert.match(sceneRow, /kind-check/);
  const autoRow = html.match(/<button[^>]*data-kind=""[^>]*>[^]*?<\/button>/)[0];
  assert.doesNotMatch(autoRow, /aria-checked="true"/);
  assert.doesNotMatch(autoRow, /kind-check/);
});

test('the classify dialog ticks Automatic when the core guessed the kind', () => {
  const { c, winOf } = kindModalContext({ url: SRC_URL, kind: 'scene', kindSource: 'auto' });
  c.sourceKindModal(SRC_URL);
  const html = winOf().html;
  const autoRow = html.match(/<button[^>]*data-kind=""[^>]*>[^]*?<\/button>/)[0];
  assert.match(autoRow, /aria-checked="true"/);
  const sceneRow = html.match(/<button[^>]*data-kind="scene"[^>]*>[^]*?<\/button>/)[0];
  assert.doesNotMatch(sceneRow, /aria-checked="true"/);
});

test('picking a kind in the classify dialog sets it through source_meta_set', async () => {
  const { c, calls, winOf } = kindModalContext(
    { url: SRC_URL, kind: 'repack', kindSource: 'manual' },
    [{ url: SRC_URL, kind: 'scene', kindSource: 'manual' }],
  );
  c.sourceKindModal(SRC_URL);
  await winOf().onClick({ dataset: { x: 'kind', kind: 'scene' } }, () => { calls.closed++; });
  assert.deepEqual(plain(calls.invoke), [{ cmd: 'source_meta_set', args: { url: SRC_URL, patch: { kind: 'scene' } } }]);
  assert.equal(calls.closed, 1);
  assert.equal(c.S.sources[0].kind, 'scene');
  assert.equal(calls.twin, 1);
});

test('Automatic in the classify dialog hands the source back to the core', async () => {
  const { c, calls, winOf } = kindModalContext(
    { url: SRC_URL, kind: 'repack', kindSource: 'manual' },
    [{ url: SRC_URL, kind: 'repack', kindSource: 'auto' }],
  );
  c.sourceKindModal(SRC_URL);
  await winOf().onClick({ dataset: { x: 'kind', kind: '' } }, () => { calls.closed++; });
  assert.deepEqual(plain(calls.invoke), [{ cmd: 'source_meta_set', args: { url: SRC_URL, patch: { kind: null } } }]);
});

test('Cancel in the classify dialog sets nothing', async () => {
  const { c, calls, winOf } = kindModalContext({ url: SRC_URL, kind: 'repack', kindSource: 'manual' });
  c.sourceKindModal(SRC_URL);
  await winOf().onClick({ dataset: { x: 'no' } }, () => { calls.closed++; });
  assert.deepEqual(plain(calls.invoke), []);
});

// ---------- the desktop paste dialog ----------
function pasteContext(ingest) {
  const calls = { invoke: [], toasts: [], closed: 0 };
  const els = { '#src-paste': { value: '{"games":[]}' }, '#src-paste-err': { hidden: true, textContent: '' } };
  let win = null;
  const c = vm.createContext({
    S: { sourceBlocked: { url: SRC_URL, error: 'CODE|' + BLOCKED }, settings: { ui: {} }, view: 'settings', setTab: 'sources', sources: [] },
    t, esc, tf,
    $: (sel) => els[sel] || null,
    modal: (html, onClick) => { win = { html, onClick }; return { scrim: true }; },
    invoke: async (cmd, args) => { calls.invoke.push({ cmd, args }); if (ingest instanceof Error) throw ingest; return ingest; },
    toast: (m, bad) => calls.toasts.push([m, !!bad]),
    setSection: () => {},
    loadCatalog: async () => {},
    fail: () => {},
  });
  vm.runInContext(topFn('sourceErrorText') + '\n' + topFn('sourcePasteModal'), c);
  return { c, calls, els, winOf: () => win };
}

test('validating pasted JSON on the desktop takes the source in as source_add would', async () => {
  const { c, calls, winOf } = pasteContext({ games: 5, sources: [SRC_URL] });
  c.sourcePasteModal(SRC_URL);
  await winOf().onClick({ dataset: { x: 'yes' } }, () => { calls.closed++; });
  assert.deepEqual(plain(calls.invoke), [{ cmd: 'source_ingest_json', args: { url: SRC_URL, text: '{"games":[]}' } }]);
  assert.deepEqual(plain(c.S.sources), [SRC_URL]);
  assert.deepEqual(plain(c.S.settings.ui.sources), [SRC_URL]);
  // The panel's refusal is answered: it goes.
  assert.equal(c.S.sourceBlocked, undefined);
  assert.equal(calls.closed, 1);
  assert.deepEqual(plain(calls.toasts), [['5 games added from the source.', false]]);
});

test('a refused paste on the desktop shows the translated words, without the code prefix', async () => {
  const { c, calls, els, winOf } = pasteContext(new Error('BAD_JSON|That text isn\'t a list the launcher can read.'));
  c.sourcePasteModal(SRC_URL);
  await winOf().onClick({ dataset: { x: 'yes' } }, () => { calls.closed++; });
  assert.equal(els['#src-paste-err'].hidden, false);
  assert.equal(els['#src-paste-err'].textContent, "That text isn't a list the launcher can read.");
  assert.deepEqual(calls.toasts, []);
  assert.equal(calls.closed, 0);
  // The refusal stays behind the scenes while the paste sheet is open.
  assert.notEqual(c.S.sourceBlocked, undefined);
});

// ---------- the poster's kind badge ----------
function posterContext(cardOptsUi) {
  const c = vm.createContext({
    S: { library: {}, owned: {}, jobs: {}, settings: { ui: cardOptsUi || {} } },
    t, esc, tf,
    status: () => '', isSaved: () => false, savedSoon: () => false,
    pct: () => 0, verGroup: () => null, needsSetup: () => false, setupDone: () => false, easyTag: () => false,
    tn: (n, one, many) => (n === 1 ? one : many.replace('{n}', n)), fmtNum: String,
    LAYERS: '[layers]', WRENCH: '[wrench]', DISC_S: '[disc]', SAVE_ICON: () => '', favMark: () => '',
    coverLabelPush: () => '', coverLabel: () => '', pic: () => '[pic]', thumbOf: String, tileThumb: () => 168, media: String,
  });
  vm.runInContext(topConst('cardOpts') + '\n' + topFn('sourceKindLabel') + '\n' + topFn('poster'), c);
  return c;
}

test('the poster wears the source game\'s kind badge beside its source name', () => {
  const c = posterContext();
  const html = c.poster({ id: 'g1', name: 'G', source: 'One', source_kind: 'repack' }, false, 1, false, 168, 0, '');
  assert.match(html, /<span class="badge tl src"[^>]*>One<\/span>/);
  assert.match(html, /<span class="badge tl kind">Repack<\/span>/);
});

test('the poster\'s kind badge stands even with the source badge switched off', () => {
  const c = posterContext({ card_opts: { source: false } });
  const html = c.poster({ id: 'g1', name: 'G', source: 'One', source_kind: 'repack' }, false, 1, false, 168, 0, '');
  assert.doesNotMatch(html, /badge tl src/);
  assert.match(html, /badge tl kind">Repack</);
});

test('a game with no kind on it (or an unknown one) wears no kind badge', () => {
  const c = posterContext();
  assert.doesNotMatch(c.poster({ id: 'g1', name: 'G' }, false, 1, false, 168, 0, ''), /badge tl kind/);
  assert.doesNotMatch(c.poster({ id: 'g1', name: 'G', source: 'One', source_kind: 'nonsense' }, false, 1, false, 168, 0, ''), /badge tl kind/);
});

// ---------- the ready-skip on install ----------
function installDoneContext(ready) {
  const calls = { matched: [] };
  const c = vm.createContext({
    t,
    invoke: async () => { if (ready instanceof Error) throw ready; return ready; },
    matchSource: async (id, name) => { calls.matched.push([id, name]); },
  });
  vm.runInContext(topFn('sourceInstallDone'), c);
  return { c, calls };
}

test('a source package that arrived ready is ready to play, and the setup ask is skipped', async () => {
  const { c, calls } = installDoneContext(true);
  const toasts = [];
  await c.sourceInstallDone('src-1', 'Synthetic Game', (m) => toasts.push(m));
  assert.deepEqual(toasts, ['Ready to play.']);
  assert.deepEqual(calls.matched, []);
});

test('a package that needs setup still goes to the recomp match', async () => {
  const { c, calls } = installDoneContext(false);
  await c.sourceInstallDone('src-1', 'Synthetic Game', () => {});
  assert.deepEqual(plain(calls.matched), [['src-1', 'Synthetic Game']]);
});

test('a trouble asking falls back to the match', async () => {
  const { c, calls } = installDoneContext(new Error('no core'));
  await c.sourceInstallDone('src-1', 'Synthetic Game', () => {});
  assert.deepEqual(plain(calls.matched), [['src-1', 'Synthetic Game']]);
});

// ---------- the desktop add field's refusal ----------
function addContext(behavior) {
  const calls = { toasts: [], failed: [] };
  const c = vm.createContext({
    S: { settings: { ui: {} }, sources: [], view: 'settings', setTab: 'sources' },
    t, esc, tf,
    invoke: async (cmd) => {
      if (cmd === 'source_add') { if (behavior instanceof Error) throw behavior; return behavior; }
      if (cmd === 'source_list') return [SRC_URL];
      return null;
    },
    toast: (m) => calls.toasts.push(m),
    fail: (e) => calls.failed.push(String(e && e.message || e)),
    loadCatalog: async () => {},
    srcTwinReset: () => {},
    setSection: () => {},
  });
  vm.runInContext(topConst('SOURCE_BLOCKED_TEXT') + '\n' + topFn('addSourceByUrl'), c);
  return { c, calls };
}

test('the refused add sets the sourceBlocked panel instead of a toast, with or without the code prefix', async () => {
  for (const err of [new Error(BLOCKED), new Error('SOURCE_BLOCKED|' + BLOCKED)]) {
    const { c, calls } = addContext(err);
    await c.addSourceByUrl(SRC_URL);
    assert.deepEqual(plain(c.S.sourceBlocked), { url: SRC_URL, error: err.message });
    assert.deepEqual(calls.failed, []);
    assert.deepEqual(calls.toasts, []);
  }
});

test('a new add starts clean: the panel of the last refusal goes', async () => {
  const { c } = addContext({ sources: [SRC_URL], games: 2 });
  c.S.sourceBlocked = { url: 'https://old.example', error: 'x' };
  await c.addSourceByUrl(SRC_URL);
  assert.equal(c.S.sourceBlocked, undefined);
  assert.deepEqual(plain(c.S.sources), [SRC_URL]);
});

test('every other refusal keeps the plain toast', async () => {
  const { c, calls } = addContext(new Error("That file isn't a list of sources."));
  await c.addSourceByUrl(SRC_URL);
  assert.equal(c.S.sourceBlocked, undefined);
  assert.equal(calls.failed.length, 1);
});

// ---------- the phone, drawn for real ----------
function phoneCtx() {
  const calls = { invoke: [], toasts: [], failed: [], sheet: null, closed: 0, refreshed: 0, twin: 0 };
  const inputs = {};
  let next = {};
  const S = {
    settings: { ui: {} },
    sources: [
      { url: SRC_URL, label: 'Example', games: 3, age: 120, enabled: true, kind: 'repack', kindSource: 'manual' },
      { url: 'https://example.com/other.json', label: '', games: 1, age: null, enabled: true },
    ],
  };
  const c = vm.createContext({
    S, t, tf, esc,
    // The page's own tables register their words with N_ (the i18n tool only collects literals).
    N_: (s) => s,
    ic: (k) => (k === 'check' ? '[check]' : '[ic]'),
    sheet: (html) => { calls.sheet = html; },
    closeSheet: () => { calls.closed++; },
    refresh: () => { calls.refreshed++; },
    soon: () => {},
    buzz: () => {},
    fail: (e) => calls.failed.push(String(e && e.message || e)),
    toast: (m, bad) => calls.toasts.push([m, !!bad]),
    loadCatalog: async () => {},
    srcTwinReset: () => { calls.twin++; },
    subHead: (title, sub) => `<h1>${title}</h1><small>${sub}</small>`,
    root: { querySelector: (sel) => inputs[sel] || null },
    invoke: async (cmd, args) => { calls.invoke.push([cmd, args]); if (next[cmd] instanceof Error) throw next[cmd]; return next[cmd]; },
  });
  // The desktop's own helpers the phone reuses, out of app.js for real — SOURCE_BLOCKED_TEXT
  // among them, so the phone's comparison is app.js's own text.
  vm.runInContext(
    [topConst('SOURCE_BLOCKED_TEXT'), topConst('SOURCE_KINDS'), topFn('sourceKindLabel'), topFn('sourceErrorText')].join('\n'),
    c,
  );
  const span = (a, b) => {
    const s = phone.indexOf(a), e = phone.indexOf(b, s);
    assert.ok(s >= 0 && e > s, `${a} … ${b}`);
    return phone.slice(s, e);
  };
  vm.runInContext(span('  function sourcesWant() {', '  function viewSettings() {'), c);
  vm.runInContext(span('  async function act(b) {', '  // A switch flips at once'), c);
  return { c, S, calls, inputs, setNext: (n) => { next = n; } };
}

test('the phone source rows wear the kind chip and the Classify as… button', () => {
  const { c } = phoneCtx();
  const html = c.sourcesHTML();
  assert.match(html, /<span class="ph-kind">Repack<\/span>/);
  assert.match(html, /data-act="ph-src-classify" data-url="https:\/\/example\.com\/list\.json"/);
  // Only the source with a kind wears the chip.
  assert.equal((html.match(/ph-kind/g) || []).length, 1);
});

test('the phone refused source\'s panel sits under the add field with its two ways in', () => {
  const { c, S } = phoneCtx();
  S.sourceBlocked = { url: SRC_URL, error: 'CODE|' + BLOCKED };
  const html = c.sourcesHTML();
  assert.match(html, /data-key="srcblocked"/);
  assert.ok(html.includes(BLOCKED));
  // The core's code prefix stays behind the scenes; the words shown are translated.
  assert.doesNotMatch(html, /CODE\|/);
  assert.match(html, /data-act="ph-src-fetch" data-url="https:\/\/example\.com\/list\.json"/);
  assert.match(html, /data-act="ph-src-paste"/);
  assert.match(html, /Fetch in browser/);
});

test('the phone classify sheet lists the eight kinds and Automatic, ticking the manual kind', async () => {
  const { c, calls } = phoneCtx();
  await c.act({ dataset: { act: 'ph-src-classify', url: SRC_URL } });
  const html = calls.sheet;
  assert.equal((html.match(/ph-step/g) || []).length, 9);
  const repackRow = html.match(/<button[^>]*data-kind="repack"[^>]*>[^]*?<\/button>/)[0];
  assert.match(repackRow, /ph-press on/);
  assert.match(repackRow, /\[check\]/);
  const autoRow = html.match(/<button[^>]*data-kind=""[^>]*>[^]*?<\/button>/)[0];
  assert.doesNotMatch(autoRow, /ph-press on/);
  assert.doesNotMatch(autoRow, /\[check\]/);
});

test('tapping a kind on the phone sets it through source_meta_set', async () => {
  const { c, S, calls, setNext } = phoneCtx();
  setNext({ source_meta_set: [{ url: SRC_URL, kind: 'scene', kindSource: 'manual' }] });
  await c.act({ dataset: { act: 'ph-src-kind', url: SRC_URL, kind: 'scene' } });
  assert.deepEqual(plain(calls.invoke[0]), ['source_meta_set', { url: SRC_URL, patch: { kind: 'scene' } }]);
  assert.equal(S.sources[0].kind, 'scene');
  assert.equal(calls.closed, 1);
  assert.equal(calls.refreshed, 1);
  assert.equal(calls.twin, 1);
});

test('Automatic on the phone hands the source back to the core', async () => {
  const { c, calls, setNext } = phoneCtx();
  setNext({ source_meta_set: [] });
  await c.act({ dataset: { act: 'ph-src-kind', url: SRC_URL, kind: '' } });
  assert.deepEqual(plain(calls.invoke[0]), ['source_meta_set', { url: SRC_URL, patch: { kind: null } }]);
});

test('the phone paste sheet carries the textarea, the error line and Validate', async () => {
  const { c, calls } = phoneCtx();
  await c.act({ dataset: { act: 'ph-src-paste', url: SRC_URL } });
  assert.match(calls.sheet, /id="ph-src-paste"/);
  assert.match(calls.sheet, /id="ph-src-paste-err"[^>]*hidden/);
  assert.match(calls.sheet, /data-act="ph-src-paste-go" data-url="https:\/\/example\.com\/list\.json"/);
  assert.match(calls.sheet, /data-close="1"/);
});

test('validating pasted JSON on the phone takes the source in', async () => {
  const { c, S, calls, inputs, setNext } = phoneCtx();
  inputs['#ph-src-paste'] = { value: '{"games":[]}' };
  inputs['#ph-src-paste-err'] = { hidden: true, textContent: '' };
  S.sourceBlocked = { url: SRC_URL, error: 'CODE|' + BLOCKED };
  setNext({ source_ingest_json: { games: 5, sources: [SRC_URL] } });
  await c.act({ dataset: { act: 'ph-src-paste-go', url: SRC_URL } });
  assert.deepEqual(plain(calls.invoke[0]), ['source_ingest_json', { url: SRC_URL, text: '{"games":[]}' }]);
  assert.deepEqual(plain(S.sources), [SRC_URL]);
  assert.deepEqual(plain(S.settings.ui.sources), [SRC_URL]);
  assert.equal(S.sourceBlocked, undefined);
  assert.equal(calls.closed, 1);
  assert.deepEqual(plain(calls.toasts), [['5 games added from the source.', false]]);
  assert.equal(calls.refreshed, 1);
});

test('a refused paste on the phone shows the translated words in the sheet', async () => {
  const { c, calls, inputs, setNext } = phoneCtx();
  inputs['#ph-src-paste'] = { value: 'not json' };
  inputs['#ph-src-paste-err'] = { hidden: true, textContent: '' };
  setNext({ source_ingest_json: new Error("BAD|That text isn't a list the launcher can read.") });
  await c.act({ dataset: { act: 'ph-src-paste-go', url: SRC_URL } });
  assert.equal(inputs['#ph-src-paste-err'].hidden, false);
  assert.equal(inputs['#ph-src-paste-err'].textContent, "That text isn't a list the launcher can read.");
  assert.deepEqual(calls.toasts, []);
  assert.equal(calls.closed, 0);
});

test('Fetch in browser on the phone opens the source and says what to do', async () => {
  const { c, calls } = phoneCtx();
  await c.act({ dataset: { act: 'ph-src-fetch', url: SRC_URL } });
  assert.deepEqual(plain(calls.invoke[0]), ['source_browser_fetch', { url: SRC_URL }]);
  assert.deepEqual(plain(calls.toasts), [['Open the source in your browser, solve its challenge, then paste the JSON here.', false]]);
});

test('the phone add that meets the browsers-only refusal sets the panel, not a toast', async () => {
  for (const err of [new Error(BLOCKED), new Error('PREFIX|' + BLOCKED)]) {
    const { c, S, calls, inputs, setNext } = phoneCtx();
    inputs['#ph-src-url'] = { value: SRC_URL };
    setNext({ source_add: err });
    await c.act({ dataset: { act: 'ph-src-add' } });
    assert.deepEqual(plain(S.sourceBlocked), { url: SRC_URL, error: err.message });
    assert.deepEqual(calls.failed, []);
    assert.equal(calls.refreshed, 1);
  }
});

test('the phone add of any other failure keeps the toast', async () => {
  const { c, S, calls, inputs, setNext } = phoneCtx();
  inputs['#ph-src-url'] = { value: SRC_URL };
  setNext({ source_add: new Error("That file isn't a list of sources.") });
  await c.act({ dataset: { act: 'ph-src-add' } });
  assert.equal(S.sourceBlocked, undefined);
  assert.equal(calls.failed.length, 1);
});

test('the phone add starts clean: the last refusal\'s panel goes', async () => {
  const { c, S, inputs, setNext } = phoneCtx();
  inputs['#ph-src-url'] = { value: SRC_URL };
  S.sourceBlocked = { url: 'https://old.example', error: 'x' };
  setNext({ source_add: { sources: [SRC_URL], games: 2 }, source_list: [{ url: SRC_URL, games: 2, enabled: true }] });
  await c.act({ dataset: { act: 'ph-src-add' } });
  assert.equal(S.sourceBlocked, undefined);
});

test('a single source refresh on the phone that meets the refusal sets the panel', async () => {
  const { c, S, calls, setNext } = phoneCtx();
  setNext({ source_refresh: new Error(BLOCKED) });
  await c.act({ dataset: { act: 'ph-src-refresh', url: SRC_URL } });
  assert.deepEqual(plain(S.sourceBlocked), { url: SRC_URL, error: BLOCKED });
  assert.deepEqual(calls.failed, []);
});

test('Refresh all on the phone with the refusal keeps the toast: nothing to point the panel at', async () => {
  const { c, S, calls, setNext } = phoneCtx();
  setNext({ source_refresh: new Error(BLOCKED) });
  await c.act({ dataset: { act: 'ph-src-refresh' } });
  assert.equal(S.sourceBlocked, undefined);
  assert.equal(calls.failed.length, 1);
});

test('a good refresh on the phone clears the panel', async () => {
  const { c, S, setNext } = phoneCtx();
  S.sourceBlocked = { url: SRC_URL, error: 'x' };
  setNext({ source_refresh: null, source_list: [{ url: SRC_URL, games: 1, enabled: true }] });
  await c.act({ dataset: { act: 'ph-src-refresh', url: SRC_URL } });
  assert.equal(S.sourceBlocked, undefined);
});