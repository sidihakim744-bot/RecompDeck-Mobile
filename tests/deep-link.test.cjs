// Browser links (recompdeck://…): a game link opens its page as it always did, a source link
// asks before anything is fetched and then follows the typed link's own road to source_add, and
// a search link lands on Discover with its words in the search. The handlers are app.js's own,
// run in a vm with what they call stubbed.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8').replace(/\r\n/g, '\n');
const fn = (name) => app.match(new RegExp(`^(?:async )?function ${name}\\([^]*?^}`, 'm'))[0];

function harness({ answer = 'add', tv = false, phone = false } = {}) {
  const seen = [];       // every call, in order: 'ask', the invoke commands, 'go:…'
  const invokes = [];    // [command, args] pairs
  let askArgs = null;
  const c = {
    S: {
      cat: { apps: [{ id: 'recompia', name: 'Recompia' }] },
      library: {}, view: 'home', setTab: '', q: '',
      settings: { ui: { sources: [] } }, sources: [],
    },
    linkWait: 0,
    console, URL, setTimeout, clearTimeout, Date, Promise,
    document: {
      querySelector: () => null,
      body: { classList: { contains: (cls) => (tv && cls === 'tv-on') || (phone && cls === 'phone-on') } },
    },
    window: Object.assign(
      tv ? { tvGoto: (view, id) => seen.push(`go:${view}:${id}`) } : {},
      phone ? { phoneGame: (id) => seen.push(`phoneGame:${id}`), phoneSearch: (q) => seen.push(`phoneSearch:${q}`) } : {},
    ),
    invoke: async (cmd, args) => {
      seen.push(cmd);
      invokes.push([cmd, args]);
      if (cmd === 'source_add') return { games: 2, sources: [args.url] };
      if (cmd === 'source_list') return [{ url: args ? args.url : '' }];
      return null;
    },
    ask: async (...args) => { seen.push('ask'); askArgs = args; return answer; },
    t: (s) => s,
    tf: (s, vars) => s.replace(/\{(\w+)\}/g, (_, k) => vars[k]),
    esc: (s) => String(s),
    go: (view, id) => seen.push(`go:${view}:${id}`),
    byId: (id) => c.S.cat.apps.find((a) => a.id === id),
    loadCatalog: async () => { seen.push('loadCatalog'); },
    srcTwinReset: () => {},
    setSection: () => {},
    toast: () => {},
    fail: (e) => seen.push(`fail:${e}`),
  };
  vm.createContext(c);
  for (const name of ['addSourceByUrl', 'waitForLink', 'openLinkedSource', 'openLinkedSearch', 'openLinkedGame', 'openLinkedRoute', 'classifySharedText', 'routeSharedText']) {
    vm.runInContext(fn(name), c);
  }
  const sourceAdds = () => invokes.filter(([cmd]) => cmd === 'source_add');
  return { c, seen, invokes, sourceAdds, askArgs: () => askArgs };
}
const flush = async () => { for (let i = 0; i < 5; i++) await new Promise((ok) => setImmediate(ok)); };

test('a confirmed source link asks first, then adds that source once', async () => {
  const h = harness();
  await h.c.openLinkedSource('https://example.com/sources/list.json');
  assert.equal(h.sourceAdds().length, 1);
  assert.equal(h.sourceAdds()[0][1].url, 'https://example.com/sources/list.json');
  // The ask came before any fetch, and showed the host and the full address.
  assert.ok(h.seen.indexOf('ask') >= 0 && h.seen.indexOf('ask') < h.seen.indexOf('source_add'), h.seen.join(','));
  const [title, text] = h.askArgs();
  assert.equal(title, 'Add a Download Source?');
  assert.match(text, /example\.com/);
  assert.match(text, /https:\/\/example\.com\/sources\/list\.json/);
});

test('a cancelled source link fetches nothing', async () => {
  const h = harness({ answer: null });
  await h.c.openLinkedSource('https://example.com/sources/list.json');
  assert.deepEqual(h.sourceAdds(), []);
  assert.ok(h.seen.includes('ask'));
});

test('a source link that is not a plain http list gets no ask and no fetch', async () => {
  for (const bad of [
    'javascript:alert(1)',
    'data:text/plain,x',
    'ftp://example.com/list.json',
    'https://user:pass@example.com/list.json',
    'https://example.com/list.json#frag',
    'https:///list.json',
  ]) {
    const h = harness();
    await h.c.openLinkedSource(bad);
    assert.deepEqual(h.seen.filter((s) => s === 'ask'), [], bad);
    assert.deepEqual(h.sourceAdds(), [], bad);
  }
});

test('a search link fills Discover search and opens it', async () => {
  const h = harness();
  await h.c.openLinkedSearch('zelda ocarina');
  assert.equal(h.c.S.q, 'zelda ocarina');
  assert.deepEqual(h.seen.filter((s) => s.startsWith('go:')), ['go:discover:undefined']);
});

test('an empty or endless search link does not open Discover', async () => {
  for (const bad of ['', '   ', 'a'.repeat(201)]) {
    const h = harness();
    await h.c.openLinkedSearch(bad);
    assert.equal(h.c.S.q, '', JSON.stringify(bad));
    assert.deepEqual(h.seen.filter((s) => s.startsWith('go:')), [], JSON.stringify(bad));
  }
});

test('a game link still opens only that game page', async () => {
  const h = harness();
  h.c.openLinkedGame('recompia');
  await flush();
  assert.deepEqual(h.seen.filter((s) => s.startsWith('go:')), ['go:game:recompia']);
  assert.deepEqual(h.sourceAdds(), []);
  const bad = harness();
  bad.c.openLinkedGame('../install');
  await flush();
  assert.deepEqual(bad.seen.filter((s) => s.startsWith('go:')), []);
});

test('the route a starting link asked for is routed like a clicked one', async () => {
  const search = harness();
  search.c.openLinkedRoute({ kind: 'search', q: 'metroid' });
  await flush();
  assert.equal(search.c.S.q, 'metroid');
  assert.deepEqual(search.seen.filter((s) => s.startsWith('go:')), ['go:discover:undefined']);

  const source = harness({ answer: null });
  source.c.openLinkedRoute({ kind: 'source', url: 'https://example.com/list.json' });
  await flush();
  assert.ok(source.seen.includes('ask'));
  assert.deepEqual(source.sourceAdds(), []);

  const game = harness();
  game.c.openLinkedRoute({ kind: 'game', id: 'recompia' });
  await flush();
  assert.deepEqual(game.seen.filter((s) => s.startsWith('go:')), ['go:game:recompia']);
});

// Text shared from another app (Android Share → RecompDeck): classified like a browser link —
// a game link opens its page, a source still asks before anything is fetched, other words search.
test('shared text is classified like a browser link', () => {
  const h = harness();
  // Field by field: the route is built inside the vm, so its prototype is not this realm's.
  const kind = (text) => { const r = h.c.classifySharedText(text); return r && [r.kind, r.id || r.url || r.q]; };
  assert.deepEqual(kind('recompdeck://game/recompia'), ['game', 'recompia']);
  assert.deepEqual(kind('recompdeck://game/recompia?play=1#x'), ['game', 'recompia']);
  assert.deepEqual(kind('recompdeck://source?url=https%3A%2F%2Fexample.com%2Flist.json'), ['source', 'https://example.com/list.json']);
  assert.deepEqual(kind('recompdeck://search?q=zelda+ocarina'), ['search', 'zelda ocarina']);
  assert.deepEqual(kind('https://example.com/list.json'), ['source', 'https://example.com/list.json']);
  assert.deepEqual(kind('zelda ocarina'), ['search', 'zelda ocarina']);
});

test('shared text that is empty, oversized or no link at all routes nowhere', () => {
  const h = harness();
  for (const bad of ['', '   ', null, 'recompdeck://install/recompia', 'recompdeck://game/', `https://example.com/${'a'.repeat(3000)}`]) {
    assert.equal(h.c.classifySharedText(bad), null, JSON.stringify(bad));
  }
});

test('shared words too long are trimmed to a search, never fetched', async () => {
  const h = harness();
  const route = h.c.classifySharedText('a'.repeat(5000));
  assert.equal(route.kind, 'search');
  assert.equal(route.q.length, 200);
  h.c.routeSharedText('a'.repeat(5000));
  await flush();
  assert.equal(h.c.S.q.length, 200);
  assert.deepEqual(h.sourceAdds(), []);
});

test('a shared source link asks before any fetch, like a followed one', async () => {
  const cancelled = harness({ answer: null });
  cancelled.c.routeSharedText('recompdeck://source?url=https%3A%2F%2Fexample.com%2Flist.json');
  await flush();
  assert.ok(cancelled.seen.includes('ask'));
  assert.deepEqual(cancelled.sourceAdds(), []);

  const confirmed = harness();
  confirmed.c.routeSharedText('https://example.com/list.json');
  await flush();
  assert.equal(confirmed.sourceAdds().length, 1);
  assert.ok(confirmed.seen.indexOf('ask') >= 0 && confirmed.seen.indexOf('ask') < confirmed.seen.indexOf('source_add'), confirmed.seen.join(','));
});

// On the phone layout the same routes land on the phone's own pages, not the desktop's underneath.
test('a game link opens the phone game page', async () => {
  const h = harness({ phone: true });
  h.c.openLinkedGame('recompia');
  await flush();
  assert.deepEqual(h.seen.filter((s) => s.startsWith('phoneGame:')), ['phoneGame:recompia']);
  assert.deepEqual(h.seen.filter((s) => s.startsWith('go:')), []);
});

test('a search link opens the phone search on its words', async () => {
  const h = harness({ phone: true });
  await h.c.openLinkedSearch('zelda ocarina');
  assert.equal(h.c.S.q, 'zelda ocarina');
  assert.deepEqual(h.seen.filter((s) => s.startsWith('phoneSearch:')), ['phoneSearch:zelda ocarina']);
  assert.deepEqual(h.seen.filter((s) => s.startsWith('go:')), []);
});

test('on the phone a source link still asks before anything is fetched', async () => {
  const h = harness({ phone: true, answer: null });
  await h.c.openLinkedSource('https://example.com/list.json');
  assert.ok(h.seen.includes('ask'));
  assert.deepEqual(h.sourceAdds(), []);
});
