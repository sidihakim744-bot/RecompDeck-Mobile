// loadCatalog must never wait forever for the list: with nothing on disk, an invoke that never
// resolves ends in the offline state (empty catalog, Offline mark). And that is not the end of
// it: while the catalog is still empty, loadCatalog asks again on its own after a bounded wait,
// one ask at a time, until a list arrives.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8').replace(/\r\n/g, '\n');

function catalogContext(invoke) {
  const from = app.indexOf('const CATALOG_WAIT_MS = ');
  const to = app.indexOf('// Android: the Library follows', from);
  assert.ok(from >= 0 && to > from);
  const ctx = vm.createContext({
    S: { library: {} },
    invoke,
    setTimeout,
    clearTimeout,
    // The draw helpers of the success path, as stubs: these tests only care which games are in.
    ownedHere: (v) => v,
    uniq: (a) => [...new Set(a)],
    thumbOf: () => '',
    tileThumb: () => '',
    catalogArt: () => '',
    webUrl: (u) => u,
    render: () => {},
  });
  vm.runInContext(app.slice(from, to), ctx);
  return ctx;
}

test('the catalog timeout helper resolves a fast answer', async () => {
  const ctx = catalogContext(() => Promise.resolve({ data: { apps: [] }, offline: false }));
  assert.deepEqual(await ctx.withCatalogTimeout(Promise.resolve({ ok: 1 }), 50), { ok: 1 });
});

test('the catalog timeout helper rejects an answer that never comes', async () => {
  const ctx = catalogContext(() => new Promise(() => {}));
  await assert.rejects(ctx.withCatalogTimeout(new Promise(() => {}), 20), /too long/);
});

async function until(filled, ms = 2000) {
  const start = Date.now();
  while (!filled()) {
    if (Date.now() - start > ms) throw new Error('timed out waiting for the catalog');
    await new Promise((r) => setTimeout(r, 5));
  }
}

test('loadCatalog ends offline when the list never arrives', async () => {
  const ctx = catalogContext(() => new Promise(() => {}));
  const started = Date.now();
  // An empty retry list: this one is only about the offline end state; the retries are below.
  await ctx.loadCatalog(false, null, 30, []);
  assert.ok(Date.now() - started < 2000, 'did not wait for the invoke');
  assert.equal(ctx.S.cat.apps.length, 0);
  assert.equal(ctx.S.cat.origins.length, 0);
  assert.equal(ctx.S.offline, true);
  // This fork removed the tester gate (catalog.rs falls back to the public list), so a failed
  // list sets no listGate at all: no gate text, signed in or out.
  assert.ok(!ctx.S.listGate);
});

test('a list that fails first arrives on the automatic retry, then stops', async () => {
  let calls = 0;
  const ctx = catalogContext(() => {
    calls += 1;
    return calls < 3
      ? Promise.reject(new Error('NET|The list took too long to arrive.'))
      : Promise.resolve({ data: { apps: [{ id: 'a', systems: ['linux'] }], origins: [] }, offline: false });
  });
  let renders = 0;
  ctx.render = () => { renders += 1; };
  await ctx.loadCatalog(false, null, 50, [10, 20, 30]);
  assert.equal(ctx.S.cat.apps.length, 0);
  assert.equal(ctx.S.offline, true);
  // No second ask from here: the retry brings the list in on its own.
  await until(() => ctx.S.cat.apps.length === 1);
  assert.equal(calls, 3);
  assert.ok(renders >= 1, 'the retry drew the filled catalog');
  assert.equal(ctx.S.offline, false);
  await new Promise((r) => setTimeout(r, 60));
  assert.equal(calls, 3, 'no further asks once the list is there');
});

test('callers that pile up share the one ask in flight', async () => {
  let calls = 0;
  const ctx = catalogContext(() => {
    calls += 1;
    return new Promise((res) => setTimeout(() => res({ data: { apps: [{ id: 'a', systems: ['linux'] }], origins: [] }, offline: false }), 40));
  });
  await Promise.all([ctx.loadCatalog(false), ctx.loadCatalog(false), ctx.loadCatalog(true)]);
  assert.equal(calls, 1);
  assert.equal(ctx.S.cat.apps.length, 1);
});

test('a failure with a catalog already there schedules no retry', async () => {
  let calls = 0;
  const ctx = catalogContext(() => {
    calls += 1;
    return Promise.reject(new Error('NET|down'));
  });
  ctx.S.cat = { apps: [{ id: 'keep' }], origins: [] };
  await ctx.loadCatalog(false, null, 50, [10, 20]);
  await new Promise((r) => setTimeout(r, 60));
  assert.equal(calls, 1);
  assert.equal(ctx.S.cat.apps[0].id, 'keep');
});
