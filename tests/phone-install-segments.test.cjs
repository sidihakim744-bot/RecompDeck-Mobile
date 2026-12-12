// The phone game's page carries the original-game note's placeholder (paintSrcBadge in app.js
// paints into the first [data-src-badge] it finds, which only the desktop page had), and asks
// for it when the page lands, like the desktop page does.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const phone = fs.readFileSync(path.join(__dirname, '../ui/phone.js'), 'utf8');
const slice = (a, b) => phone.slice(phone.indexOf(a), phone.indexOf(b, phone.indexOf(a)));

const esc = (x) => String(x ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

function pageContext(extra = {}) {
  const c = vm.createContext(Object.assign({
    S: { libs: [], account: null },
    P: {},
    window: {},
    el: { gp: {} },
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (m, k) => (k in v ? v[k] : m)),
    esc,
    img: () => '',
    pageArt: () => '',
    coverBox: () => 'COVER',
    coverUrl: () => '',
    shownFirst: (s) => s,
    conDot: () => '',
    conName: () => '',
    GENRES: {},
    verPillPh: () => '',
    fmtN: String,
    sizeOf: () => '',
    freeLine: () => '',
    verText: String,
    tagsOf: () => [],
    moreLike: () => [],
    htmlFill: (s) => s,
    devName: () => '',
    date: String,
    soonNoteText: () => '',
    copyBox: () => '',
    playBox: () => '',
    achBox: () => '',
    gameAbout: () => '',
    revSection: () => '',
    pageRows: () => '',
    secHead: (s) => s,
    card: () => '',
    ic: () => '',
    stateOf: () => 'get',
    jobOf: () => null,
    isSaved: () => false,
    ring: () => '',
    pct: () => 0,
    jobText: () => '',
    OS_NAME: {},
    pcWhere: () => '',
    segBarHTML: () => 'SEGBAR',
    srcTwinId: () => '',
  }, extra));
  vm.runInContext(slice('  function ctaHTML(a)', '  // Where a rectangle sits'), c);
  return c;
}

test("the phone game page has the original-game note's placeholder above the main button", () => {
  const c = pageContext();
  const html = c.gameHTML({ id: 'game-1', name: 'Some Game', players: 0, downloads: 0 });
  const at = html.indexOf('data-src-badge="game-1"');
  assert.ok(at >= 0, html);
  assert.ok(at < html.indexOf('ph-cta'), html);
});

test('landing on the phone game page asks for the original-game note', () => {
  const asked = [];
  const c = pageContext({
    loadReadme: () => {},
    sharpen: () => {},
    $: () => null,
    paintSrcBadge: (id) => asked.push(id),
  });
  vm.runInContext(slice('  function pageReady(a)', '  function openGame('), c);
  c.pageReady({ id: 'game-1' });
  assert.deepEqual(asked, ['game-1']);
});
