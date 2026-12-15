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

// The held line (S.dlQ, and the updates waiting for a build, S.updQ): on the phone as on the
// desktop's Downloads, ↑/↓ decides who starts next, and the lines sit in starting order.
test('a held install has Move up and Move down buttons, the ends disabled', () => {
  const c = dlContext(
    { jobs: { lostodyssey: { phase: 'queued', held: true }, srcgame: { phase: 'queued', held: true } }, dlQ: [{ id: 'lostodyssey' }, { id: 'srcgame' }], updQ: [] },
    APPS,
  );
  const html = c.paneDownloads();
  assert.match(html, /data-act="dl-up" data-id="lostodyssey" aria-label="Move up" disabled>↑<\/button>/);
  assert.match(html, /data-act="dl-down" data-id="srcgame" aria-label="Move down" disabled>↓<\/button>/);
});

test('an update held for a build has move buttons in its own line', () => {
  const c = dlContext(
    { jobs: { lostodyssey: { phase: 'queued', held: true }, srcgame: { phase: 'queued', held: true } }, dlQ: [], updQ: ['srcgame', 'lostodyssey'] },
    APPS,
  );
  const html = c.paneDownloads();
  assert.match(html, /data-act="dl-up" data-id="lostodyssey" aria-label="Move up">↑<\/button>/);
});

test('a download already in the core queue has no move buttons on the phone either', () => {
  const c = dlContext({ jobs: { lostodyssey: { phase: 'queued' }, srcgame: { phase: 'download' } }, dlQ: [], updQ: [] }, APPS);
  assert.doesNotMatch(c.paneDownloads(), /data-act="dl-(up|down)"/);
});

test('the lines sit in starting order: core first, then the held line, then the build-waiting updates', () => {
  const apps = {
    corequeued: { id: 'corequeued', name: 'Core Queued' },
    moving: { id: 'moving', name: 'Moving' },
    helda: { id: 'helda', name: 'Held A' },
    heldb: { id: 'heldb', name: 'Held B' },
    upda: { id: 'upda', name: 'Update A' },
  };
  // Jobs in the scrambled order they were started in: the held ones first, the moving one last.
  const c = dlContext(
    {
      jobs: { upda: { phase: 'queued', held: true }, heldb: { phase: 'queued', held: true }, helda: { phase: 'queued', held: true }, corequeued: { phase: 'queued' }, moving: { phase: 'download' } },
      dlQ: [{ id: 'helda' }, { id: 'heldb' }],
      updQ: ['upda'],
    },
    apps,
  );
  assert.deepEqual(JSON.parse(JSON.stringify(c.downloadList().map((r) => r.a.id))), ['corequeued', 'moving', 'helda', 'heldb', 'upda']);
  assert.equal(c.downloadList().length, 5);
});

test('the segment badge is the shown list, and Updates still counts its own list', () => {
  const view = slice('  function viewLibrary()', '  // ---------- Coming Soon');
  assert.match(view, /const dls = downloadList\(\)\.length/);
  assert.match(view, /ups = updatesList\(\)\.length/);
  assert.doesNotMatch(view, /uniq\(\[\.\.\.Object\.keys\(S\.jobs\)/);
});

// The Download chain on the phone: the recomp has no job yet, the copy does — held in the
// line or moving — and the two are still one grouped line anchored on the recomp, its
// cancel acting on the copy's job.
test('in a chain, a held copy groups with its recomp as one line before the recomp starts', () => {
  const S = {
    jobs: { srcgame: { phase: 'queued', held: true } },
    twinOf: TWIN,
    twinChain: { lostodyssey: { sourceId: 'srcgame' } },
    dlQ: [{ id: 'srcgame' }],
    updQ: [],
  };
  const c = dlContext(S, APPS);
  assert.equal(c.downloadList().length, 1);
  assert.match(c.paneDownloads(), /data-key="d:lostodyssey"/);
  assert.match(c.paneDownloads(), /data-act="cancel" data-id="srcgame"/);
});

test("in a chain, the grouped line's words follow the copy's job", () => {
  const S = {
    jobs: { srcgame: { phase: 'download', done: 1, total: 4 } },
    twinOf: TWIN,
    twinChain: { lostodyssey: { sourceId: 'srcgame' } },
  };
  const c = vm.createContext({
    S,
    t: (s) => s,
    esc: (x) => String(x ?? ''),
    uniq: (a) => [...new Set(a.filter(Boolean))],
    jobOf: (id) => S.jobs[id] || (S.paused || {})[id],
    appOf: (id) => APPS[id] || null,
    installSegments: () => [],
    coverBox: () => '',
    ring: () => '',
    jobText: (id) => (S.jobs[id] ? `text of ${id}` : ''),
    ic: () => '',
    empty: (icon, html) => `EMPTY ${html}`,
  });
  vm.runInContext(slice('  const srcTwinId', '  function updatesList()'), c);
  const html = c.paneDownloads();
  assert.match(html, /text of srcgame/);
  assert.doesNotMatch(html, /text of lostodyssey/);
});
