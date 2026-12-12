// The Library segment's Downloads badge counts the lines paneDownloads shows: a recomp and
// the original game downloaded for it are one line (one install), however many jobs stand
// behind it.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const phone = fs.readFileSync(path.join(__dirname, '../ui/phone.js'), 'utf8');
const slice = (a, b) => phone.slice(phone.indexOf(a), phone.indexOf(b, phone.indexOf(a)));

function dlContext(S, apps) {
  const c = vm.createContext({
    S,
    t: (s) => s,
    esc: (x) => String(x ?? ''),
    uniq: (a) => [...new Set(a.filter(Boolean))],
    jobOf: (id) => S.jobs[id] || (S.paused || {})[id],
    appOf: (id) => apps[id] || null,
    installSegments: () => [],
    coverBox: () => '',
    ring: () => '',
    jobText: () => '',
    ic: () => '',
    empty: (icon, html) => `EMPTY ${html}`,
  });
  vm.runInContext(slice('  const srcTwinId', '  function updatesList()'), c);
  return c;
}

const APPS = { lostodyssey: { id: 'lostodyssey', name: 'Lost Odyssey' }, srcgame: { id: 'srcgame', name: 'Original Game' } };
const TWIN = { srcgame: 'lostodyssey' };
const rowsIn = (html) => html.match(/class="ph-lrow ph-dlrow"/g)?.length || 0;

test('a recomp and its original game downloading together are one Downloads line', () => {
  const c = dlContext({ jobs: { lostodyssey: {}, srcgame: {} }, twinOf: TWIN }, APPS);
  assert.equal(c.downloadList().length, 1);
  assert.equal(rowsIn(c.paneDownloads()), 1);
  assert.match(c.paneDownloads(), /data-key="d:lostodyssey"/);
});

test('when the recomp job is gone, the grouped line stays anchored on it', () => {
  const c = dlContext({ jobs: { srcgame: {} }, twinOf: TWIN }, APPS);
  assert.equal(c.downloadList().length, 1);
  assert.match(c.paneDownloads(), /data-key="d:lostodyssey"/);
  assert.match(c.paneDownloads(), /data-open="lostodyssey"/);
});

test('a paused original game still groups with its recomp', () => {
  const c = dlContext({ jobs: { lostodyssey: {} }, paused: { srcgame: {} }, twinOf: TWIN }, APPS);
  assert.equal(c.downloadList().length, 1);
});

test('two installs that are not linked count as two lines', () => {
  const c = dlContext({ jobs: { lostodyssey: {}, srcgame: {} }, twinOf: {} }, APPS);
  assert.equal(c.downloadList().length, 2);
  assert.equal(rowsIn(c.paneDownloads()), 2);
});

test('the segment badge is the shown list, and Updates still counts its own list', () => {
  const view = slice('  function viewLibrary()', '  // ---------- Coming Soon');
  assert.match(view, /const dls = downloadList\(\)\.length/);
  assert.match(view, /ups = updatesList\(\)\.length/);
  assert.doesNotMatch(view, /uniq\(\[\.\.\.Object\.keys\(S\.jobs\)/);
});
