const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');
const topFn = (name) => app.match(new RegExp(`^(?:async )?function ${name}\\([^]*?^}`, 'm'))[0];

const helpers = {
  t: (s) => s,
  esc: String,
  tf: (s, values) => s.replace(/\{(\w+)\}/g, (_, k) => values[k]),
  fmtB: String,
};

// The needsDebrid filter of the source browser, with the real helpers.
function ctxWith(code, extra = {}) {
  const c = vm.createContext({ ...helpers, S: { libs: [], disk: {} }, ...extra });
  vm.runInContext(code, c);
  return c;
}

test('a source entry without needsDebrid counts as ready to download', () => {
  const c = ctxWith(topFn('sbNeedsDebrid') + topFn('sbFilterOk'));
  assert.equal(c.sbFilterOk({ name: 'Old source game' }, 'ready'), true);
  assert.equal(c.sbFilterOk({ name: 'Old source game' }, 'needs'), false);
  assert.equal(c.sbFilterOk({ name: 'Old source game', needsDebrid: false }, 'ready'), true);
});

test('needsDebrid entries only pass the Needs Debrid chip', () => {
  const c = ctxWith(topFn('sbNeedsDebrid') + topFn('sbFilterOk'));
  const g = { name: 'Hosted game', needsDebrid: true };
  assert.equal(c.sbFilterOk(g, 'needs'), true);
  assert.equal(c.sbFilterOk(g, 'ready'), false);
  assert.equal(c.sbFilterOk(g, 'all'), true);
  assert.equal(c.sbFilterOk(g, ''), true);
  assert.equal(c.sbFilterOk(null, 'ready'), true);
});

// The Library's size sorts, with the real comparator and S.disk standing in.
const sizeCtx = (disk) => ctxWith(topFn('libSizeVal') + topFn('libSizeCmp'), { S: { disk } });
const sized = (id, extra = {}) => ({ g: { id, ...extra }, a: { id, name: id } });

test('Largest First puts the biggest recorded size first', () => {
  const c = sizeCtx({});
  const list = [sized('a', { size: 10 }), sized('b', { size: 99 }), sized('c', { size: 50 })];
  assert.deepEqual(list.slice().sort(c.libSizeCmp(1)).map((x) => x.g.id), ['b', 'c', 'a']);
});

test('Smallest First puts the smallest recorded size first', () => {
  const c = sizeCtx({});
  const list = [sized('a', { size: 10 }), sized('b', { size: 99 }), sized('c', { size: 50 })];
  assert.deepEqual(list.slice().sort(c.libSizeCmp(-1)).map((x) => x.g.id), ['a', 'c', 'b']);
});

test('games of unknown size go last in both size sorts', () => {
  const c = sizeCtx({});
  const list = [sized('known', { size: 10 }), sized('unknown')];
  assert.deepEqual(list.slice().sort(c.libSizeCmp(1)).map((x) => x.g.id), ['known', 'unknown']);
  assert.deepEqual(list.slice().sort(c.libSizeCmp(-1)).map((x) => x.g.id), ['known', 'unknown']);
});

test('the size its page read from disk counts when no size was recorded', () => {
  const c = sizeCtx({ b: 500 });
  const list = [sized('a', { size: 10 }), sized('b')];
  assert.deepEqual(list.slice().sort(c.libSizeCmp(1)).map((x) => x.g.id), ['b', 'a']);
  assert.equal(c.libSizeVal(sized('b', { size: 3 })), 3);
});

// The clipboard helpers, with stand-ins for the browser pieces.
test('copyText writes through the async clipboard when there is one', async () => {
  let written = null;
  const c = ctxWith(topFn('canCopyText') + topFn('copyText'), {
    navigator: { clipboard: { writeText: async (v) => { written = v; } } },
  });
  assert.equal(c.canCopyText(), true);
  assert.equal(await c.copyText('issue text'), true);
  assert.equal(written, 'issue text');
});

test('copyText falls back to a textarea when the clipboard refuses', async () => {
  let picked = null;
  const ta = { style: {}, select() { picked = this.value; }, remove() {} };
  const c = ctxWith(topFn('canCopyText') + topFn('copyText'), {
    navigator: { clipboard: { writeText: async () => { throw new Error('denied'); } } },
    document: { createElement: () => ta, execCommand: () => true, body: { append() {} } },
  });
  assert.equal(await c.copyText('fallback text'), true);
  assert.equal(picked, 'fallback text');
});

test('without any clipboard, copying reports failure instead of throwing', async () => {
  const c = ctxWith(topFn('canCopyText') + topFn('copyText'), { navigator: {} });
  assert.equal(c.canCopyText(), false);
  assert.equal(await c.copyText(''), false);
});

// The Downloads header's free-space line.
test('the Downloads header shows the free space of the default library', () => {
  const c = ctxWith(topFn('dlFreeLine'), { S: { libs: [{ path: '/a', free: 100 }, { path: '/b', default: true, free: 2048 }] } });
  assert.match(c.dlFreeLine(), /2048 free/);
});

test('no free space known: no line in the Downloads header', () => {
  assert.equal(ctxWith(topFn('dlFreeLine')).dlFreeLine(), '');
  assert.equal(ctxWith(topFn('dlFreeLine'), { S: { libs: [{ path: '/a' }] } }).dlFreeLine(), '');
});

// The finished-download toast's Open Downloads action.
test('a finished download toast offers Open Downloads', () => {
  const seen = [];
  const c = ctxWith(topFn('toastDone'), { toast: (...args) => seen.push(args) });
  c.toastDone('Game is ready to play.');
  assert.equal(seen.length, 1);
  assert.equal(seen[0][0], 'Game is ready to play.');
  assert.match(seen[0][2], /data-go="downloads"/);
  assert.match(seen[0][2], /Open Downloads/);
});

// The Settings filter and Discover's "something is narrowing this" check.
test('the Settings filter keeps sections whose name has the text', () => {
  const c = ctxWith(topFn('setTabOk'));
  assert.equal(c.setTabOk('Download sources', 'source'), true);
  assert.equal(c.setTabOk('Download sources', 'SOURCE'), true);
  assert.equal(c.setTabOk('Download sources', 'pads'), false);
  assert.equal(c.setTabOk('Download sources', ''), true);
  assert.equal(c.setTabOk('Download sources', '  '), true);
});

test('only real filters count as narrowing Discover', () => {
  const c = ctxWith(topFn('findActive'));
  assert.equal(c.findActive({ genre: 'rpg' }), true);
  assert.equal(c.findActive({ easy: true }), true);
  assert.equal(c.findActive({ source: 'Mine' }), true);
  assert.equal(c.findActive({ hideEnded: true, sort: 'new' }), false);
  assert.equal(c.findActive({}), false);
  assert.equal(c.findActive(null), false);
});
