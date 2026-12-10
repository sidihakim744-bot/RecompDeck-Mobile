// Settings → Networking: the catalog address (`settings.ui.catalog_url`, empty for the
// default) and its fresh time (`catalog_ttl_hours`, 1..168, six by default), saved through
// saveUi like every other ui setting. The core reads them in catalog.rs (catalog_url_for,
// catalog_ttl_hours); these are the window's halves of the same values.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const read = (f) => fs.readFileSync(path.join(__dirname, '../ui', f), 'utf8');
const app = read('app.js');
const appFn = (name) => app.match(new RegExp(`^(?:async )?function ${name}\\([^]*?^}`, 'm'))[0];
const consts = app.match(/^const DEFAULT_CATALOG_URL = .*$/m)[0];
const esc = (x) => String(x ?? '').replace(/[&<>"']/g, (ch) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch]));

function context(ui, inputs) {
  const c = vm.createContext({
    S: { settings: { ui: ui || {} } },
    N_: (x) => x,
    t: (x) => x,
    esc,
    hideNameRow: () => '',
    $: (sel) => (inputs || {})[sel] || null,
    saveUi: async (patch) => { c.saved = patch; },
    toast: () => {},
    fail: (e) => { throw e; },
  });
  vm.runInContext([consts, appFn('catalogTtlFromUi'), appFn('saveCatalogSettings'), appFn('networkGroup')].join('\n'), c);
  return c;
}

test('the catalog refresh defaults to six hours and is bounded to 1..168', () => {
  const c = context({});
  assert.equal(c.catalogTtlFromUi({}), 6);
  assert.equal(c.catalogTtlFromUi({ catalog_ttl_hours: '' }), 6);
  assert.equal(c.catalogTtlFromUi({ catalog_ttl_hours: 2 }), 2);
  assert.equal(c.catalogTtlFromUi({ catalog_ttl_hours: 0 }), 1);
  assert.equal(c.catalogTtlFromUi({ catalog_ttl_hours: 999 }), 168);
  assert.equal(c.catalogTtlFromUi({ catalog_ttl_hours: 2.6 }), 3);
});

test('Networking offers the catalog address with the default as its placeholder', () => {
  const c = context({ catalog_url: 'https://example.com/cat.json', catalog_ttl_hours: 999 });
  const group = (title, body) => body, row = (k, d, ctl) => ctl;
  const html = c.networkGroup(group, row, { proxy: '', ui: { catalog_url: 'https://example.com/cat.json', catalog_ttl_hours: 999 } });
  assert.match(html, /id="catalog-url" type="text"[^>]*placeholder="https:\/\/sidihakim744-bot\.github\.io\/RecompDeck-Catalog\/data\/catalog\.json"[^>]*value="https:\/\/example\.com\/cat\.json"/);
  assert.match(html, /id="catalog-ttl" type="number" min="1" max="168" step="1" value="168"/);
  assert.match(html, /data-act="catalog-save"/);
  const fresh = c.networkGroup(group, row, { proxy: '' });
  assert.match(fresh, /id="catalog-ttl"[^>]*value="6"/);
  assert.match(fresh, /id="catalog-url"[^>]*value=""/);
});

test('saving the catalog fields stores the trimmed address and the bounded hours', async () => {
  const c = context({}, { '#catalog-url': { value: '  https://example.com/cat.json  ' }, '#catalog-ttl': { value: '999' } });
  await c.saveCatalogSettings();
  assert.equal(c.saved.catalog_url, 'https://example.com/cat.json');
  assert.equal(c.saved.catalog_ttl_hours, 168);
  // Empty or not http(s) is saved empty, which the core reads as the default address.
  const c2 = context({}, { '#catalog-url': { value: 'ftp://example.com/cat.json' }, '#catalog-ttl': { value: '' } });
  await c2.saveCatalogSettings();
  assert.equal(c2.saved.catalog_url, '');
  assert.equal(c2.saved.catalog_ttl_hours, 6);
});
