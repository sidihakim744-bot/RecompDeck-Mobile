// loadCatalog must never wait forever for the list: with nothing on disk, an invoke that never
// resolves ends in the offline state (empty catalog, Offline mark), so Refresh can try again.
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
    S: {},
    invoke,
    setTimeout,
    clearTimeout,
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

test('loadCatalog ends offline when the list never arrives', async () => {
  const ctx = catalogContext(() => new Promise(() => {}));
  const started = Date.now();
  await ctx.loadCatalog(false, null, 30);
  assert.ok(Date.now() - started < 2000, 'did not wait for the invoke');
  assert.equal(ctx.S.cat.apps.length, 0);
  assert.equal(ctx.S.cat.origins.length, 0);
  assert.equal(ctx.S.offline, true);
  // This fork removed the tester gate (catalog.rs falls back to the public list), so a failed
  // list sets no listGate at all: no gate text, signed in or out.
  assert.ok(!ctx.S.listGate);
});
