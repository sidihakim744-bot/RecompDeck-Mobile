// The phone's PC Companion page (Settings → Your PC → PC Companion), against the companion command
// contract: the pairing link is pasted and the core reads it (companion_pair answers with the
// pairing it kept); the page shows the PC's status, library, jobs and updates; it sends two things
// to the PC (queue an install, send a source); the core's refusals come back as stable codes
// ("companion-offline", "busy", "companion-unpaired", …) and the page shows words for them. The
// page's slice of phone.js runs in a sandbox with the core's answers scripted, as the phone's other
// tests run their slices: what's asserted is what the page does, not what it says about doing it.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const phone = fs.readFileSync(path.join(__dirname, '../ui/phone.js'), 'utf8');
const css = fs.readFileSync(path.join(__dirname, '../ui/phone.css'), 'utf8');
const SECTION = phone.slice(phone.indexOf('  // ---------- PC Companion ----------'), phone.indexOf('  function viewSettings() {'));
assert.ok(SECTION.length > 5000, 'the PC Companion section is there to run');
const tick = () => new Promise((r) => setTimeout(r, 0));
// What the sandbox built lives in its own realm: compared as plain data, as the phone's other
// tests compare what their slices hand back.
const plain = (v) => JSON.parse(JSON.stringify(v));

// companion_state's two answers, as the core gives them.
const PAIRED_STATE = { paired: true, host: '192.168.1.10', port: 8791, name: 'Desk' };
const UNPAIRED_STATE = { paired: false, host: '', port: 0, name: '' };
const STATUS = { v: 1, name: 'Desk', version: '1.2.3', games: 12, jobs: 1, updates: 2 };
const LIB = { games: [
  { id: 'g1', name: 'Ready Game', tag: 'v1.0', version: '1.0', state: 'ready' },
  { id: 'g2', name: 'Copy Game', tag: 'v2.0', version: '', state: 'needs_copy' },
  { id: 'g3', name: 'Busy Game', tag: '', version: '', state: 'installing' },
  { id: 'g4', name: 'New Game', tag: '', version: '', state: 'not_ready' },
] };
const JOBS = { jobs: [{ id: 'g3', name: 'Busy Game', phase: 'download', pct: 42 }] };
const UPS = { updates: [{ id: 'g1', name: 'Ready Game', installed_tag: 'v1.0', latest_tag: 'v1.1' }] };
const ALL = (over) => Object.assign({
  companion_state: PAIRED_STATE, companion_status: STATUS, companion_library: LIB,
  companion_jobs: JOBS, companion_updates: UPS,
}, over || {});

// The page's sandbox: the core's answers scripted per command (a value, a function of none, or
// {reject: code}); the taps' side effects (sheets, toasts, redraws, polls) recorded.
function compContext(over = {}) {
  const calls = { invoke: [], sheets: [], toasts: [], refresh: 0, closed: 0, buzz: [], intervals: [], cleared: [] };
  const script = over.script || {};
  const inputs = over.inputs || {};
  const P = Object.assign({ subs: [], on: true }, over.P || {});
  const c = vm.createContext({
    S: { library: {}, settings: { ui: {} }, os: 'android' },
    P, bp: null,
    document: { hidden: false },
    root: { querySelector: (sel) => inputs[sel.replace(/^#/, '')] || null },
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => (v && k in v ? v[k] : '{' + k + '}')),
    tn: (n, one, many) => (n === 1 ? one : many).replace('{n}', n),
    N_: (s) => s,
    esc: (x) => String(x ?? '').replace(/[&<>"']/g, (ch) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch])),
    fmtNum: (n) => String(n),
    ic: (k) => `IC:${k}`,
    img: (u) => `IMG:${u}`,
    coverUrl: (a) => `cover:${a.id}`,
    coverBox: (a) => `COV:${a.id}`,
    appOf: (id) => (over.apps || {})[id] || null,
    subHead: (title, sub) => `HEAD:${title}|${sub || ''}`,
    secHead: (title, more) => `SEC:${title}|${more || ''}`,
    empty: (icon, html) => `EMPTY:${icon}|${html}`,
    sheet: (html) => { calls.sheets.push(html); },
    closeSheet: () => { calls.closed++; },
    paint: () => {},
    refresh: () => { calls.refresh++; },
    soon: () => {},
    buzz: (kind) => { calls.buzz.push(kind || 'tap'); },
    toast: (msg, bad) => { calls.toasts.push([msg, !!bad]); },
    setInterval: (fn, ms) => { calls.intervals.push({ fn, ms }); return calls.intervals.length; },
    clearInterval: (id) => { calls.cleared.push(id); },
    invoke: (cmd, args) => {
      calls.invoke.push([cmd, args]);
      const r = script[cmd];
      if (typeof r === 'function') return Promise.resolve().then(r);
      if (r && typeof r === 'object' && 'reject' in r) return Promise.reject(new Error(r.reject));
      return Promise.resolve(r === undefined ? null : JSON.parse(JSON.stringify(r)));
    },
  });
  vm.runInContext(SECTION, c);
  // The section's const arrows live in the sandbox's lexical scope, not on it: handed out here.
  vm.runInContext('globalThis.X = { compErrText, compLine };', c);
  return { c, calls };
}
const cmds = (calls) => calls.invoke.map((x) => x[0]);

// ---------- the page's shapes ----------

test('before the pairing is read, the page says Loading and asks nothing of the PC', () => {
  const { c, calls } = compContext({ script: {} });
  const first = c.companionHTML();
  assert.match(first, /HEAD:PC Companion\|Loading…/);
  assert.match(first, /ph-spin/);
  assert.doesNotMatch(first, /comp-pair/);
  assert.deepEqual(cmds(calls), ['companion_state']);
});

test('with no pairing saved, the page shows how it works and the pairing field, and stops there', async () => {
  const { c, calls } = compContext({ script: { companion_state: UNPAIRED_STATE } });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  assert.match(html, /How It Works/);
  assert.match(html, /id="ph-comp-link"/);
  assert.match(html, /placeholder="recompdeck:\/\/companion\?host=\.\.\."/);
  assert.match(html, /data-act="comp-pair"/);
  assert.match(html, />Pair</);
  // The link is pasted, not scanned: the page says so plainly, and says what the PC's QR holds.
  assert.match(html, /can&#39;t scan QR codes yet/);
  assert.deepEqual(cmds(calls), ['companion_state']);
});

test('paired, the page shows the PC, its counts, the jobs, the updates and the library', async () => {
  const { c } = compContext({ script: ALL() });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  // The status card: the PC's name, its launcher's version, and the three counts.
  assert.match(html, /data-key="compstat"/);
  assert.match(html, /<b dir="auto">Desk<\/b>/);
  assert.match(html, /RecompDeck 1\.2\.3/);
  assert.match(html, /<b>12<\/b><span>Games<\/span>/);
  assert.match(html, /<b>1<\/b><span>Jobs<\/span>/);
  assert.match(html, /<b>2<\/b><span>Updates<\/span>/);
  assert.match(html, /data-act="comp-refresh"/);
  // The job: its name, its phase in the phone's words, and the bar at its percent.
  assert.match(html, /SEC:Jobs\|/);
  assert.match(html, /data-key="cjob:g3"/);
  assert.match(html, /Downloading/);
  assert.match(html, /width:42%/);
  assert.match(html, />42%</);
  // The update: from which build to which, and the button that sends it to the PC.
  assert.match(html, /SEC:Updates\|/);
  assert.match(html, /v1\.0 → v1\.1/);
  assert.match(html, /data-act="comp-queue" data-id="g1">Update on PC</);
  // The library: the count, the covers of the games the phone knows, and the send field.
  assert.match(html, /SEC:Library\|4 games/);
  assert.match(html, /data-key="clib:g2"/);
  assert.match(html, /Needs Original Files/);
  assert.match(html, /id="ph-comp-src"/);
  assert.match(html, /Send a Source/);
  assert.match(html, /data-act="comp-source">Send</);
  assert.match(html, /Unpair This PC/);
});

test('a game the phone\'s catalog knows shows its cover; one it doesn\'t shows the PC\'s mark', async () => {
  const lib = { games: [{ id: 'g1', name: 'Known', tag: '', version: '', state: 'ready' }, { id: 'g9', name: 'Unknown', tag: '', version: '', state: 'ready' }] };
  const { c } = compContext({ script: ALL({ companion_library: lib }), apps: { g1: { id: 'g1', name: 'Known' } } });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  assert.match(html, /COV:g1/);
  assert.match(html, /ph-clcov/);
});

test('the PC\'s five library states read in the player\'s words, and only the sendable ones get a button', async () => {
  const states = ['ready', 'needs_setup', 'needs_copy', 'not_ready', 'installing'];
  const games = states.map((state, i) => ({ id: 'x' + i, name: 'G' + i, tag: 'v1', version: '', state }));
  const { c } = compContext({ script: ALL({ companion_library: { games }, companion_updates: { updates: [] }, companion_status: Object.assign({}, STATUS, { games: 6 }) }) });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  for (const w of ['Ready', 'Needs Setup', 'Needs Original Files', 'Not Ready', 'Installing']) assert.ok(html.includes(w), w);
  assert.equal((html.match(/comp-queue/g) || []).length, 3);
  for (const i of [1, 2, 3]) assert.match(html, new RegExp(`data-act="comp-queue" data-id="x${i}"`));
  for (const i of [0, 4]) assert.doesNotMatch(html, new RegExp(`data-act="comp-queue" data-id="x${i}"`));
});

test('a library state outside the contract shows no badge and never the raw code', async () => {
  const games = [{ id: 'x7', name: 'Odd', tag: '', version: '', state: 'half-there' }];
  const { c } = compContext({ script: ALL({ companion_library: { games } }) });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  assert.match(html, /data-key="clib:x7"/);
  assert.doesNotMatch(html, /half-there/);
  assert.doesNotMatch(html, /ph-svb/);
});

test('an empty library on the PC says so, in words', async () => {
  const { c } = compContext({ script: ALL({ companion_library: { games: [] } }) });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  assert.match(html, /SEC:Library\|/);
  assert.match(html, /EMPTY:pc\|No games on your PC yet\./);
});

// ---------- the core's codes, in words ----------

test('every stable code says its own thing, and an unknown one reads as the plain failure', () => {
  const { c } = compContext();
  const words = {
    'companion-offline': /Can't reach your PC/,
    'companion-unauthorized': /no longer accepts this phone's key/,
    unauthorized: /no longer accepts this phone's key/,
    'companion-unpaired': /isn't paired with your PC any more/,
    'companion-failed': /couldn't do that/,
    failed: /couldn't do that/,
    'companion-bad-link': /isn't a RecompDeck pairing link/,
    'companion-bad-token': /key isn't right/,
    unknown_game: /doesn't know that game/,
    busy: /busy on your PC right now/,
    bad_url: /isn't a link your PC can read/,
    source_failed: /couldn't read that source/,
  };
  for (const [code, re] of Object.entries(words)) assert.match(c.X.compErrText(code), re, code);
  // An Error from the core, an object with a message, an empty string: all read as the failure.
  assert.match(c.X.compErrText(new Error('busy')), /busy on your PC/);
  assert.match(c.X.compErrText({ message: 'companion-offline' }), /Can't reach your PC/);
  assert.match(c.X.compErrText('something-new'), /couldn't do that/);
  assert.match(c.X.compErrText(''), /couldn't do that/);
  // Two pairs share words on purpose (the client's code and the server's for the same story);
  // every other code is its own sentence.
  const said = new Set(Object.keys(words).map((code) => c.X.compErrText(code)));
  assert.equal(said.size, Object.keys(words).length - 2);
});

// ---------- the presses ----------

test('pairing sends the whole link as typed, trimmed, and takes the pairing the answer gives', async () => {
  const { c, calls } = compContext({
    script: ALL({ companion_pair: PAIRED_STATE }),
    inputs: { 'ph-comp-link': { value: '  recompdeck://companion?host=10.0.0.5&port=8791&token=abc  ' } },
  });
  const b = { disabled: false };
  await c.compPairAct(b);
  assert.deepEqual(plain(calls.invoke.find((x) => x[0] === 'companion_pair')), ['companion_pair', { link: 'recompdeck://companion?host=10.0.0.5&port=8791&token=abc' }]);
  // The answer carries the pairing: no second ask for it.
  assert.ok(!cmds(calls).includes('companion_state'), 'the pairing came with the answer');
  assert.deepEqual(plain(calls.toasts), [['Paired with Desk.', false]]);
  for (const cmd of ['companion_status', 'companion_library', 'companion_jobs', 'companion_updates']) {
    assert.ok(cmds(calls).includes(cmd), cmd);
  }
  assert.equal(calls.intervals.length, 1);
  assert.equal(calls.intervals[0].ms, 5000);
  assert.ok(calls.refresh > 0);
  assert.ok(calls.buzz.includes('ok'));
});

test('a pairing the core didn\'t keep reads as the plain failure, not as a pairing', async () => {
  const { c, calls } = compContext({ script: { companion_pair: {} }, inputs: { 'ph-comp-link': { value: 'recompdeck://companion?host=a&port=1&token=b' } } });
  const b = { disabled: false };
  await c.compPairAct(b);
  assert.deepEqual(plain(calls.toasts), [["Your PC couldn't do that. Try again in a bit.", true]]);
  assert.equal(b.disabled, false);
  assert.deepEqual(calls.intervals, []);
});

test('a pairing link the core can\'t read toasts its words and leaves the button ready', async () => {
  const { c, calls } = compContext({ script: { companion_pair: { reject: 'companion-bad-link' } }, inputs: { 'ph-comp-link': { value: 'nope' } } });
  const b = { disabled: false };
  await c.compPairAct(b);
  assert.deepEqual(plain(calls.toasts), [["That isn't a RecompDeck pairing link. Copy the whole link from your PC.", true]]);
  assert.equal(b.disabled, false);
  assert.equal(calls.refresh, 0);
  assert.deepEqual(calls.intervals, []);
});

test('an empty pairing field sends nothing at all', async () => {
  const { c, calls } = compContext({ inputs: { 'ph-comp-link': { value: '   ' } } });
  const b = { disabled: false };
  await c.compPairAct(b);
  assert.deepEqual(calls.invoke, []);
  assert.equal(b.disabled, false);
});

test('queueing a game asks the PC once and says it is queued', async () => {
  const { c, calls } = compContext({ script: ALL({ companion_queue: { queued: true } }) });
  c.companionHTML();
  await tick();
  const b = { disabled: false, dataset: { id: 'g2' } };
  await c.compQueueAct(b);
  assert.deepEqual(plain(calls.invoke.find((x) => x[0] === 'companion_queue')), ['companion_queue', { id: 'g2' }]);
  assert.deepEqual(plain(calls.toasts), [['Queued on your PC.', false]]);
  assert.ok(calls.refresh > 0);
});

test('a PC too busy to queue says so and keeps the button for another press', async () => {
  const { c, calls } = compContext({ script: ALL({ companion_queue: { reject: 'busy' } }) });
  c.companionHTML();
  await tick();
  const b = { disabled: false, dataset: { id: 'g2' } };
  await c.compQueueAct(b);
  assert.deepEqual(plain(calls.toasts), [['That game is busy on your PC right now.', true]]);
  assert.equal(b.disabled, false);
  assert.equal(calls.refresh, 0);
});

test('a game the PC doesn\'t know says so, in words', async () => {
  const { c, calls } = compContext({ script: ALL({ companion_queue: { reject: 'unknown_game' } }) });
  c.companionHTML();
  await tick();
  await c.compQueueAct({ disabled: false, dataset: { id: 'gone' } });
  assert.deepEqual(plain(calls.toasts), [["Your PC doesn't know that game. Refresh the list.", true]]);
});

test('sending a source reads the field, trims it, clears it and counts the PC\'s games', async () => {
  const input = { value: ' https://example.dev/game ' };
  const { c, calls } = compContext({ script: ALL({ companion_send_source: { added: true, name: 'Game', games: 7 } }), inputs: { 'ph-comp-src': input } });
  await c.compSourceAct({ disabled: false });
  assert.deepEqual(plain(calls.invoke.find((x) => x[0] === 'companion_send_source')), ['companion_send_source', { url: 'https://example.dev/game' }]);
  assert.equal(input.value, '');
  assert.deepEqual(plain(calls.toasts), [['7 games added on your PC.', false]]);
  assert.ok(calls.refresh > 0);
});

test('a source the PC can\'t read keeps the field as it was and says why', async () => {
  const input = { value: 'not a url' };
  const { c, calls } = compContext({ script: ALL({ companion_send_source: { reject: 'bad_url' } }), inputs: { 'ph-comp-src': input } });
  const b = { disabled: false };
  await c.compSourceAct(b);
  assert.deepEqual(plain(calls.toasts), [["That isn't a link your PC can read. Use the project's full page link.", true]]);
  assert.equal(input.value, 'not a url');
  assert.equal(b.disabled, false);
});

test('an empty source field sends nothing', async () => {
  const { c, calls } = compContext({ script: ALL(), inputs: { 'ph-comp-src': { value: '' } } });
  await c.compSourceAct({ disabled: false });
  assert.deepEqual(calls.invoke, []);
});

test('unpairing is asked for first, then forgets the pairing and shows the form again', async () => {
  let saved = PAIRED_STATE;
  const { c, calls } = compContext({ script: { companion_state: () => saved, companion_forget: true, companion_status: { reject: 'companion-offline' } } });
  c.companionHTML();
  await tick();
  c.compForgetSheet();
  assert.match(calls.sheets[0], /Unpair this PC\?/);
  assert.match(calls.sheets[0], /This phone stops talking to your PC/);
  assert.match(calls.sheets[0], /data-act="comp-forget-go"/);
  assert.match(calls.sheets[0], /data-close="1"/);
  assert.equal(calls.closed, 0);
  saved = UNPAIRED_STATE;
  await c.compForgetGo();
  const fg = calls.invoke.find((x) => x[0] === 'companion_forget');
  assert.ok(fg, 'the core was asked to forget');
  assert.equal(fg[1], undefined);
  assert.equal(calls.closed, 1);
  assert.deepEqual(plain(calls.toasts), [['Unpaired.', false]]);
  assert.ok(calls.refresh > 0);
  await tick();
  const html = c.companionHTML();
  assert.match(html, /How It Works/);
  assert.doesNotMatch(html, /compstat/);
  // The poll, once it notices there's no pairing, stops itself.
  calls.intervals[0].fn();
  assert.deepEqual(calls.cleared, [1]);
});

// ---------- connectivity, on the page ----------

test('a PC that can\'t be reached shows its words and Try Again, and nothing else pretends to answer', async () => {
  const off = { reject: 'companion-offline' };
  const { c } = compContext({ script: ALL({ companion_status: off, companion_library: off, companion_jobs: off, companion_updates: off }) });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  assert.match(html, /Can&#39;t reach your PC/);
  assert.match(html, /data-act="comp-refresh">Try Again</);
  assert.doesNotMatch(html, /ph-comp-link/);
  assert.doesNotMatch(html, /SEC:Library/);
  assert.doesNotMatch(html, /SEC:Jobs/);
});

test('a key the PC doesn\'t know shows its words and the pairing field again', async () => {
  const un = { reject: 'unauthorized' };
  const { c } = compContext({ script: ALL({ companion_status: un, companion_library: un, companion_jobs: un, companion_updates: un }) });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  assert.match(html, /no longer accepts this phone&#39;s key/);
  assert.match(html, /data-key="comprepair"/);
  assert.match(html, /id="ph-comp-link"/);
  assert.match(html, /data-act="comp-pair"/);
});

test('a pairing the PC says is gone falls back to the pairing form, not to an error page', async () => {
  const gone = { reject: 'companion-unpaired' };
  const { c } = compContext({ script: ALL({ companion_status: gone, companion_library: gone, companion_jobs: gone, companion_updates: gone }) });
  c.companionHTML();
  await tick();
  const html = c.companionHTML();
  assert.match(html, /How It Works/);
  assert.doesNotMatch(html, /compstat/);
  assert.doesNotMatch(html, /SEC:Library/);
});

test('Try Again asks the PC everything again', async () => {
  let down = true;
  const { c, calls } = compContext({ script: { companion_state: PAIRED_STATE, companion_status: () => (down ? Promise.reject(new Error('companion-offline')) : STATUS), companion_library: { games: [] }, companion_jobs: { jobs: [] }, companion_updates: { updates: [] } } });
  c.companionHTML();
  await tick();
  assert.match(c.companionHTML(), /Can&#39;t reach your PC/);
  down = false;
  const before = calls.invoke.length;
  await c.compRefreshAct({ disabled: false });
  assert.ok(calls.invoke.length > before);
  assert.ok(calls.refresh > 0);
});

// ---------- the poll ----------

test('the poll keeps the page fresh while it is the one showing, and never restarts on a redraw', async () => {
  const { c, calls } = compContext({ script: ALL(), P: { subs: [{ t: 'companion' }] } });
  c.companionHTML();
  await tick();
  assert.equal(calls.intervals.length, 1);
  assert.equal(calls.intervals[0].ms, 5000);
  // Drawing the page again must not start a second poll.
  c.companionHTML();
  assert.equal(calls.intervals.length, 1);
  const before = calls.invoke.length;
  calls.intervals[0].fn();
  await tick();
  assert.equal(calls.invoke.length, before + 4);
});

test('the poll stops itself once the companion page is no longer the one showing', async () => {
  const ctx = compContext({ script: ALL() });
  ctx.c.P.subs = [{ t: 'companion' }];
  ctx.c.companionHTML();
  await tick();
  const { calls } = ctx;
  const before = calls.invoke.length;
  ctx.c.P.subs = [{ t: 'settings' }];
  calls.intervals[0].fn();
  assert.deepEqual(calls.cleared, [1]);
  assert.equal(calls.invoke.length, before);
  calls.intervals[0].fn();
  assert.equal(calls.invoke.length, before);
});

test('the poll rests behind Big Picture and a hidden screen instead of asking', async () => {
  const ctx = compContext({ script: ALL() });
  ctx.c.P.subs = [{ t: 'companion' }];
  ctx.c.companionHTML();
  await tick();
  const before = ctx.calls.invoke.length;
  // Big Picture covers the phone: the tick leaves the page alone (and the poll for later).
  vm.runInContext('bp = { on: true };', ctx.c);
  ctx.calls.intervals[0].fn();
  assert.equal(ctx.calls.invoke.length, before);
  assert.deepEqual(ctx.calls.cleared, []);
  // The screen off: the same rest, and nothing cleared either.
  vm.runInContext('bp = null;', ctx.c);
  ctx.c.document.hidden = true;
  ctx.calls.intervals[0].fn();
  assert.equal(ctx.calls.invoke.length, before);
  assert.deepEqual(ctx.calls.cleared, []);
  // Back to the page: it asks again.
  ctx.c.document.hidden = false;
  ctx.calls.intervals[0].fn();
  await tick();
  assert.equal(ctx.calls.invoke.length, before + 4);
});

// ---------- Settings' row ----------

test('Settings\' row line: loading, not paired, the PC\'s name, or "Your PC" without one', async () => {
  const loading = compContext({ script: {} });
  assert.equal(loading.c.X.compLine(), 'Loading…');
  const none = compContext({ script: { companion_state: UNPAIRED_STATE } });
  await none.c.compReadState();
  assert.equal(none.c.X.compLine(), 'Not paired yet');
  const named = compContext({ script: { companion_state: PAIRED_STATE } });
  await named.c.compReadState();
  assert.equal(named.c.X.compLine(), 'Desk');
  const unnamed = compContext({ script: { companion_state: { paired: true, host: 'h', port: 8791, name: '' } } });
  await unnamed.c.compReadState();
  assert.equal(unnamed.c.X.compLine(), 'Your PC');
});

test('Settings\' row reads the pairing once and never polls', async () => {
  const { c, calls } = compContext({ script: { companion_state: PAIRED_STATE } });
  c.compLineWant();
  c.compLineWant();
  await tick();
  assert.equal(calls.invoke.filter((x) => x[0] === 'companion_state').length, 1);
  assert.deepEqual(calls.intervals, []);
  assert.equal(c.X.compLine(), 'Desk');
});

// ---------- how it's wired into the phone ----------

test('the page is wired into Settings, the sub-page stack, the taps and the stylesheet', () => {
  assert.match(phone, /compLineWant\(\);/);
  assert.match(phone, /data-key="comp"><h3>\$\{esc\(t\('Your PC'\)\)\}<\/h3>/);
  assert.match(phone, /link\('pc', t\('PC Companion'\), compLine\(\), 'data-sub="companion"'\)/);
  assert.match(phone, /if \(s\.t === 'companion'\) return companionHTML\(\);/);
  assert.match(phone, /if \(d\.sub === 'companion'\) compEnter\(\);/);
  for (const a of ['comp-pair', 'comp-refresh', 'comp-queue', 'comp-source', 'comp-forget', 'comp-forget-go']) {
    assert.ok(phone.includes(`case '${a}':`), a);
  }
  assert.match(css, /\.ph-compcov\{[^}]*display:grid/);
});

test('the page asks the core by the commands the core registers', () => {
  // The names phone.js invokes are the names lib.rs registers: a rename on either side breaks
  // the page, and this is where it shows.
  const cmds = ['companion_state', 'companion_pair', 'companion_status', 'companion_library', 'companion_jobs', 'companion_updates', 'companion_queue', 'companion_send_source', 'companion_forget'];
  for (const cmd of cmds) assert.ok(phone.includes(`'${cmd}'`), `phone.js asks for ${cmd}`);
  const lib = fs.readFileSync(path.join(__dirname, '../src-tauri/src/lib.rs'), 'utf8');
  for (const cmd of cmds) assert.ok(lib.includes(`fn ${cmd}(`), `lib.rs registers ${cmd}`);
});

// ---------- the texts, in every language ----------

test('every text the page shows is in every language file, with the right forms', () => {
  const keys = new Set();
  const add = (lit) => keys.add(vm.runInNewContext(lit));
  let m;
  const re = /(?:^|[^\w.$])(?:t|tf|N_)\(\s*('(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")/g;
  while ((m = re.exec(SECTION))) add(m[1]);
  const reTn = /tn\([^)]*?,\s*('(?:[^'\\]|\\.)*')\s*,\s*('(?:[^'\\]|\\.)*')\s*\)/g;
  while ((m = reTn.exec(SECTION))) { add(m[1]); add(m[2]); }
  assert.ok(keys.size > 40, 'the page has its texts');
  const dir = path.join(__dirname, '../ui/i18n');
  const codes = fs.readdirSync(dir).filter((f) => f.endsWith('.json')).map((f) => f.slice(0, -5));
  assert.ok(codes.length >= 22, 'every language file is there');
  const holes = (s) => (s.match(/\{\w+\}/g) || []).sort().join(',');
  for (const code of codes) {
    const d = JSON.parse(fs.readFileSync(path.join(dir, code + '.json'), 'utf8'));
    for (const k of keys) {
      assert.ok(k in d, `${code} misses ${JSON.stringify(k)}`);
      const v = String(d[k]);
      const counted = k.includes('{n}');
      if (counted && (code === 'pl' || code === 'ru' || code === 'uk')) assert.equal(v.split('|').length, 3, `${code}: ${k}`);
      if (counted && code === 'ar') assert.ok([1, 4].includes(v.split('|').length), `${code}: ${k}`);
      for (const part of v.split('|')) {
        const ok = holes(part) === holes(k) || (counted && holes(part) === holes(k.replace('{n}', '')));
        assert.ok(ok, `${code}: placeholders of ${JSON.stringify(k)} in ${JSON.stringify(part)}`);
      }
    }
  }
});