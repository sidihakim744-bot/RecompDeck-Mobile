// The fork's About screens and the phone Settings sections it was missing: Download sources
// (list, add by URL, on/off, remove), Game accounts (Steam by API key, GOG and Epic by sign-in code),
// and the catalog address / refresh, download limit, Data Saver and FPS Overlay fields.
// Everything here draws or taps the real functions out of app.js and phone.js in a vm, with the
// core answers as fixtures, like tests/game-accounts.test.cjs draws the desktop card.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');
const app = read('app.js'), phone = read('phone.js');
const OUR_REPO = 'https://github.com/sidihakim744-bot/RecompDeck-Mobile';
const OUR_DOCS = `${OUR_REPO}/blob/main/docs/DEVELOPERS.md`;
const GPL_CREDIT = 'Based on RecompLauncher by Ruben L. and its contributors, GPL-3.0';
assert.equal(app.match(/const OUR_REPO = '([^']+)';/)[1], OUR_REPO);
assert.equal(app.match(/const OUR_DOCS = OUR_REPO \+ '([^']+)';/)[1], '/blob/main/docs/DEVELOPERS.md');
const fn = (src, name) => src.match(new RegExp(`^function ${name}\\([^]*?^}`, 'm'))[0];
// Objects made inside the vm carry its realm's prototypes; compare them as plain data.
const plain = (v) => JSON.parse(JSON.stringify(v));
const span = (src, a, b) => {
  const s = src.indexOf(a), e = src.indexOf(b, s);
  assert.ok(s >= 0 && e > s, `${a} … ${b}`);
  return src.slice(s, e);
};

// ---------- the desktop About window, rendered for real ----------
test('the About window links this fork\'s repository, credits upstream in plain text, and nothing upstream is clickable', async () => {
  const start = app.indexOf('function aboutModal() {');
  const end = app.indexOf('async function loadPads() {', start);
  assert.ok(start >= 0 && end > start);
  const opened = [];
  let win = {};
  const c = vm.createContext({
    S: { version: '0.95.0-beta.9', os: 'android', arch: 'aarch64' },
    OS_NAME: { android: 'Android' },
    OUR_REPO,
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]),
    esc: String,
    verName: String,
    modal: (html, onClick) => { win = { html, onClick }; return {}; },
    invoke: async (cmd, args) => { opened.push([cmd, args]); },
    fail: (e) => { throw e; },
    checkLauncher: () => {},
  });
  vm.runInContext(app.slice(start, end), c);
  c.aboutModal();
  assert.doesNotMatch(win.html, /recomplauncher\.com|discord|Support Us|elripalda\.com|Made by Ripalda/i);
  assert.match(win.html, /data-x="repo"/);
  assert.match(win.html, /On GitHub/);
  assert.match(win.html, /data-x="update"/);
  assert.match(win.html, new RegExp(GPL_CREDIT.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')));
  await win.onClick({ dataset: { x: 'repo' } });
  assert.deepEqual(plain(opened), [['open_url', { url: OUR_REPO }]]);
});

// The fork has no website: the developer guide buttons (the game page's Developer tab and Settings'
// Developers section) and the Launcher Support issue's SDK links go to the docs in its repository.
test('the developer guide and SDK links go to the fork\'s repository docs, never upstream', () => {
  assert.equal((app.match(/data-url="\$\{esc\(OUR_DOCS\)\}"/g) || []).length, 2);
  assert.match(app, /It writes the file and adds it to your release:', OUR_DOCS, ''/);
  assert.doesNotMatch(app, /recompstore\.com\/hub|recomplauncher\.com\/sdk/);
});

// ---------- the phone Settings page, sources page and Steam card, rendered for real ----------
function phoneCtx() {
  const calls = { invoke: [], savedUi: [], toasts: [], sheet: null, failed: [], opened: [] };
  const inputs = {};
  const S = {
    os: 'android', version: '0.95.0-beta.9', libs: [], account: {}, library: {},
    settings: { ui: { catalog_url: 'https://example.com/cat.json', dl_limit_kbps: 512 }, start_in_tv: false, hide_ai: false, share_usage: false, share_stats: false },
    sources: [
      { url: 'https://example.com/list.json', label: 'Example', games: 3, age: 120, enabled: true },
      { url: 'https://example.com/off.json', label: '', games: 1, age: null, enabled: false },
    ],
    steamAccount: {}, steamGames: null, steamGamesQ: '',
  };
  let next = {};
  const c = vm.createContext({
    S, OUR_REPO, GPL_CREDIT,
    t: (s) => s,
    // The page's own tables register their words with N_ (the i18n tool only collects literals).
    N_: (s) => s,
    tc: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]),
    tn: (n, one, many) => (n === 1 ? one : many.replace('{n}', n)),
    esc: String,
    ui: () => S.settings.ui || {},
    img: (u) => `<img src="${u}">`,
    ic: () => '<ic>',
    seg: () => '<seg>',
    sw: (key, on) => `<sw data-sw="${key}" data-on="${!!on}">`,
    appOf: () => null,
    // What steamRecompFor (app.js, loaded below) asks about the catalog, as in game-accounts.
    visible: () => S.__visibleApps || [],
    all: () => S.__visibleApps || [],
    verGroup: (a) => (a && a._group) || null,
    leadOf: (g, among) => (among && among.length ? among : g.list).find((x) => x.id === g.pick) || (among && among.length ? among : g.list)[0],
    byId: (id) => (S.__visibleApps || []).find((a) => a.id === id) || null,
    openGame: (id) => { calls.opened.push(id); },
    parseSize: () => 0,
    freeLine: () => '',
    updatesList: () => [],
    copiesLine: () => 'copies line',
    liteLine: () => 'lite line',
    engine: () => '',
    fmtB: String,
    conColor: () => '#fff',
    subHead: (title, sub) => `<h1>${title}</h1><small>${sub}</small>`,
    coverUrl: () => '',
    soon: () => {},
    refresh: () => {},
    buzz: () => {},
    fail: (e) => { calls.failed.push(String(e && e.message || e)); },
    toast: (msg, err) => calls.toasts.push([msg, !!err]),
    saveUi: async (patch) => { calls.savedUi.push(patch); S.settings.ui = Object.assign({}, S.settings.ui, patch); },
    loadCatalog: async () => {},
    srcTwinReset: () => { calls.twinReset = (calls.twinReset || 0) + 1; },
    sheet: (html) => { calls.sheet = html; },
    root: { querySelector: (sel) => inputs[sel] || null },
    invoke: async (cmd, args) => { calls.invoke.push([cmd, args]); if (next[cmd] instanceof Error) throw next[cmd]; return next[cmd]; },
    LANGS: [], THEMES: ['dark', 'oled', 'light'], SIZE_LABELS: ['90%', '100%', '110%'], SIZE_KEYS: ['s', 'm', 'l'],
    PC_DISCOVERY: false, pcOn: () => false,
    TABS: { home: 'Home', settings: 'Settings' }, TABS_FIXED: ['home', 'settings'], PAD_MODES: ['ask', 'bp', 'phone'],
    pref: {
      tabs: () => ['home', 'settings'], theme: () => 'dark', size: () => 'm', labels: () => true,
      haptics: () => true, bpStyle: () => 'phone', bpSize: () => 'm', padMode: () => 'ask',
      bold: () => false, contrast: () => false, solid: () => false, lite: () => false, still: () => false,
    },
    window: { reviewAskOn: () => true },
  });
  c.window = c;
  // The desktop's own helpers the phone reuses, out of app.js for real.
  vm.runInContext(app.match(/^const DEFAULT_CATALOG_URL = '[^']+';/m)[0], c);
  vm.runInContext(['catalogTtlFromUi', 'steamGamesFiltered', 'steamAchievementsHtml', 'steamTrailersHtml', 'recompForKey', 'steamRecompFor'].map((n) => fn(app, n)).join('\n'), c);
  // The phone's sources and game-account pieces, then its Settings page and tap handler.
  vm.runInContext(span(phone, '  function sourcesWant() {', '  function viewSettings() {'), c);
  vm.runInContext(span(phone, '  function viewSettings() {', '  // Achievements as a tab of its own'), c);
  vm.runInContext(span(phone, '  async function act(b) {', '  // A switch flips at once'), c);
  // The Settings page reads the PC Companion's pairing once, for its row's line. These tests are
  // about the sources and the game accounts, so the pairing is answered here and the read never
  // happens under them (the companion page's own tests script that read).
  vm.runInContext('COMP.asked = true;', c);
  return { c, S, calls, inputs, setNext: (n) => { next = n; } };
}

const owned = [
  { appid: 570, name: 'Dota 2', playtime_hours: 3, icon: 'dota.png' },
  { appid: 220, name: 'Half-Life 2', playtime_hours: 12.4, icon: '' },
];

test('phone Settings carries Download sources, game accounts, catalog fields, download limit, Data Saver and FPS Overlay', () => {
  const { c } = phoneCtx();
  const html = c.viewSettings();
  // Sources entry and its switch.
  assert.match(html, /data-key="srcs"/);
  assert.match(html, /data-sub="sources"/);
  assert.match(html, /data-sw="srcdl"/);
  assert.match(html, /4 games/);
  // Game accounts (optional): Steam fields and the Epic/GOG sign-in fields, no game actions yet.
  assert.match(html, /data-key="gacc"/);
  assert.match(html, /<h3>Game accounts \(optional\)<\/h3>/);
  assert.match(html, /id="ph-steam-key" type="password"/);
  assert.match(html, /id="ph-steam-id"[^>]*placeholder="SteamID64"/);
  assert.match(html, /data-act="ph-steam-save"/);
  assert.match(html, /data-act="ph-steam-apikey"/);
  assert.match(html, /data-act="ph-epic-open"/);
  assert.match(html, /data-act="ph-gog-open"/);
  assert.doesNotMatch(html, /ph-steam-play|ph-steam-games|ph-steam-disconnect/);
  // Catalog address + refresh hours (the desktop's settings, its default as placeholder), and
  // the download limit, both saved by their own buttons.
  assert.match(html, /id="ph-cat-url"[^>]*value="https:\/\/example\.com\/cat\.json"/);
  assert.match(html, /sidihakim744-bot\.github\.io\/RecompDeck-Catalog\/data\/catalog\.json/);
  assert.match(html, /id="ph-cat-ttl"[^>]*value="6"/);
  assert.match(html, /data-act="ph-cat-save"/);
  assert.match(html, /id="ph-dl-limit"[^>]*value="512"/);
  assert.match(html, /data-act="ph-dl-save"/);
  // Data Saver and the FPS overlay ride the shared ui settings.
  assert.match(html, /data-sw="datasaver" data-on="false"/);
  assert.match(html, /data-sw="fpsovl" data-on="false"/);
  // About: this fork's repository and the plain-text GPL credit, nothing upstream clickable.
  assert.match(html, /data-act="repo"/);
  assert.match(html, new RegExp(GPL_CREDIT.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')));
  assert.doesNotMatch(html, /data-act="(discord|support|site)"|Support Us|recomplauncher\.com/i);
  // Rendering Settings asks for no source or Steam answer (the list was already in hand here).
  assert.match(html, />Download sources<\/h3>/);
});

test('with Steam connected and its games loaded, each phone row carries Play, Install, Trailers and Achievements', () => {
  const { c, S } = phoneCtx();
  S.steamAccount = { connected: true, steam_id: '76561198000000001' };
  S.steamGames = owned;
  const html = c.viewSettings();
  assert.match(html, /Connected as 76561198000000001\./);
  assert.match(html, /data-act="ph-steam-disconnect"/);
  assert.match(html, /id="ph-steam-q"/);
  // Most-played first, as the desktop's filter sorts them.
  assert.ok(html.indexOf('Half-Life 2') < html.indexOf('Dota 2'));
  assert.match(html, /12 hours played/);
  for (const act of ['ph-steam-play', 'ph-steam-install', 'ph-steam-trailers', 'ph-steam-achievements']) {
    assert.match(html, new RegExp(`data-act="${act}" data-appid="220"`));
  }
});

test('a matched phone Steam row offers its recomp by name and score, with no Steam copy, and tapping it opens the recomp', async () => {
  const { c, S, calls } = phoneCtx();
  S.steamAccount = { connected: true, steam_id: '76561198000000001' };
  S.steamGames = owned;
  S.steamMatches = { 220: [{ appid: 220, name: 'Half-Life 2', recomp_id: 'hl2-recomp', recomp_name: 'Half-Life 2 Recomp', score: 100, strong: true }] };
  S.__visibleApps = [{ id: 'hl2-recomp', name: 'Half-Life 2 Recomp' }];
  const html = c.viewSettings();
  assert.match(html, /data-act="ph-steam-recomp" data-id="hl2-recomp">Recomp: Half-Life 2 Recomp · 100\/100<\/button>/);
  // No Steam copy on the phone: Android has no steamapps folder to point at.
  assert.doesNotMatch(html, /steam-copy|Use Your Steam Copy/);
  // The four existing actions are still there beside it, and the unmatched game has no recomp button.
  for (const act of ['ph-steam-play', 'ph-steam-install', 'ph-steam-trailers', 'ph-steam-achievements']) {
    assert.match(html, new RegExp(`data-act="${act}" data-appid="220"`));
  }
  assert.equal((html.match(/data-act="ph-steam-recomp"/g) || []).length, 1);
  await c.act({ dataset: { act: 'ph-steam-recomp', id: 'hl2-recomp' } });
  assert.deepEqual(calls.opened, ['hl2-recomp']);
  assert.deepEqual(calls.invoke, []);
});

test('the phone loads Steam matches separately, so a matching failure leaves the games list standing', async () => {
  const ok = phoneCtx();
  ok.S.steamAccount = { connected: true, steam_id: '76561198000000001' };
  const match = { appid: 220, name: 'Half-Life 2', recomp_id: 'hl2-recomp', recomp_name: 'Half-Life 2 Recomp', score: 100, strong: true };
  ok.setNext({ steam_owned: owned, steam_matches: [match] });
  await ok.c.act({ dataset: { act: 'ph-steam-games' } });
  assert.deepEqual(plain(ok.calls.invoke.map(([cmd]) => cmd)), ['steam_owned', 'steam_matches']);
  assert.deepEqual(plain(ok.S.steamGames), plain(owned));
  assert.deepEqual(plain(ok.S.steamMatches), { 220: [match] });
  assert.deepEqual(ok.calls.failed, []);

  const bad = phoneCtx();
  bad.S.steamAccount = { connected: true, steam_id: '76561198000000001' };
  bad.setNext({ steam_owned: owned, steam_matches: new Error('no matches') });
  await bad.c.act({ dataset: { act: 'ph-steam-games' } });
  assert.deepEqual(plain(bad.S.steamGames), plain(owned));
  assert.deepEqual(plain(bad.S.steamMatches), {});
  assert.deepEqual(bad.calls.failed, []);
});

test('the phone sources page lists its sources, adds by URL, and carries each source\'s on/off and remove', () => {
  const { c } = phoneCtx();
  const html = c.sourcesHTML();
  assert.match(html, /<h1>Download sources<\/h1>/);
  assert.match(html, /id="ph-src-url"/);
  assert.match(html, /data-act="ph-src-add">Add<\/button>/);
  assert.match(html, /data-key="src:https:\/\/example\.com\/list\.json"/);
  assert.match(html, /3 games · 2 min ago/);
  assert.match(html, /data-sw="srctoggle" data-url="https:\/\/example\.com\/off\.json"/);
  assert.match(html, /· Off/);
  assert.match(html, /data-act="ph-src-remove" data-url="https:\/\/example\.com\/list\.json"/);
  assert.match(html, /data-act="ph-src-refresh"/);
});

test('tapping Add on the phone calls source_add, reloads the list and says how many games came', async () => {
  const { c, S, calls, inputs, setNext } = phoneCtx();
  inputs['#ph-src-url'] = { value: 'https://example.com/new.json' };
  setNext({
    source_add: { sources: ['https://example.com/new.json'], games: 7 },
    source_list: [{ url: 'https://example.com/new.json', label: '', games: 7, age: 0, enabled: true }],
  });
  await c.act({ dataset: { act: 'ph-src-add' } });
  assert.deepEqual(plain(calls.invoke[0]), ['source_add', { url: 'https://example.com/new.json' }]);
  assert.equal(calls.invoke[1][0], 'source_list');
  assert.deepEqual(plain(S.settings.ui.sources), ['https://example.com/new.json']);
  assert.equal(S.sources.length, 1);
  assert.equal(calls.twinReset, 1);
  assert.deepEqual(plain(calls.toasts), [['7 games added from the source.', false]]);
  assert.deepEqual(calls.failed, []);
});

test('tapping Save on the phone\'s Steam fields calls steam_set and keeps the connected state it answered', async () => {
  const { c, S, calls, inputs, setNext } = phoneCtx();
  inputs['#ph-steam-key'] = { value: 'the-key' };
  inputs['#ph-steam-id'] = { value: '76561198000000001' };
  setNext({ steam_set: { connected: true, steam_id: '76561198000000001' } });
  await c.act({ dataset: { act: 'ph-steam-save' } });
  assert.deepEqual(plain(calls.invoke), [['steam_set', { key: 'the-key', steamId: '76561198000000001' }]]);
  assert.deepEqual(plain(S.steamAccount), { connected: true, steam_id: '76561198000000001' });
  assert.equal(S.steamGames, null);
  assert.deepEqual(plain(calls.toasts), [['Connected to Steam as 76561198000000001.', false]]);
});

test('the phone\'s catalog Save writes the desktop\'s two settings, empty meaning the default address', async () => {
  const { c, calls, inputs } = phoneCtx();
  inputs['#ph-cat-url'] = { value: 'https://example.com/other.json' };
  inputs['#ph-cat-ttl'] = { value: '24' };
  await c.act({ dataset: { act: 'ph-cat-save' } });
  assert.deepEqual(plain(calls.savedUi), [{ catalog_url: 'https://example.com/other.json', catalog_ttl_hours: 24 }]);
  inputs['#ph-cat-url'] = { value: 'not a url' };
  inputs['#ph-cat-ttl'] = { value: '' };
  await c.act({ dataset: { act: 'ph-cat-save' } });
  assert.deepEqual(plain(calls.savedUi[1]), { catalog_url: '', catalog_ttl_hours: 6 });
});

test('the phone\'s About repository row opens this fork\'s repository, and a Steam trailer sheet plays through the desktop view', async () => {
  const { c, calls, setNext } = phoneCtx();
  await c.act({ dataset: { act: 'repo' } });
  assert.deepEqual(plain(calls.invoke), [['open_url', { url: OUR_REPO }]]);
  setNext({ steam_store: { name: 'Portal', movies: [{ name: 'Launch', mp4: 'https://example.com/a.mp4', poster: 'https://example.com/a.jpg' }] } });
  await c.act({ dataset: { act: 'ph-steam-trailers', appid: '400' } });
  assert.deepEqual(plain(calls.invoke[1]), ['steam_store', { appid: 400 }]);
  assert.match(calls.sheet, /<video controls[^>]*src="https:\/\/example\.com\/a\.mp4"/);
  assert.match(calls.sheet, /data-close="1"/);
  assert.doesNotMatch(calls.sheet, /data-x="no"/);
});

const gogOwned = [
  { id: '111', name: 'Alpha Quest' },
  { id: '222', name: 'Beta Quest' },
];

test('phone Settings shows the experimental GOG sign-in and code field, with no games actions until connected', () => {
  const { c, calls } = phoneCtx();
  const html = c.viewSettings();
  assert.match(html, /Experimental\. Connect with a code from GOG's official sign-in page/);
  assert.match(html, /data-act="ph-gog-open">Open GOG Sign-In<\/button>/);
  assert.match(html, /id="ph-gog-code" type="text" autocomplete="off"/);
  assert.match(html, /data-act="ph-gog-save">Connect<\/button>/);
  assert.doesNotMatch(html, /ph-gog-games|ph-gog-disconnect|id="ph-gog-q"|Show My GOG Games/);
  assert.deepEqual(calls.invoke, []);
});

test('with GOG connected and its games loaded, a matched phone row offers its recomp and no copy button, and tapping it opens the recomp', async () => {
  const { c, S, calls } = phoneCtx();
  S.gogAccount = { connected: true, user_id: '12345' };
  S.gogGames = gogOwned;
  S.gogMatches = { 111: [{ id: '111', name: 'Alpha Quest', recomp_id: 'alpha-recomp', recomp_name: 'Alpha Quest Recomp', score: 100, strong: true }] };
  S.__visibleApps = [{ id: 'alpha-recomp', name: 'Alpha Quest Recomp' }];
  const html = c.viewSettings();
  assert.match(html, /Connected as 12345\./);
  assert.match(html, /data-act="ph-gog-disconnect"/);
  assert.match(html, /id="ph-gog-q"/);
  assert.match(html, /data-act="ph-gog-recomp" data-id="alpha-recomp">Recomp: Alpha Quest Recomp · 100\/100<\/button>/);
  // No local-copy button for GOG on the phone either.
  assert.doesNotMatch(html, /gog-copy|Use Your GOG Copy|steam-copy/);
  assert.equal((html.match(/data-act="ph-gog-recomp"/g) || []).length, 1);
  await c.act({ dataset: { act: 'ph-gog-recomp', id: 'alpha-recomp' } });
  assert.deepEqual(calls.opened, ['alpha-recomp']);
  assert.deepEqual(calls.invoke, []);
});

test('the phone loads GOG matches separately, so a matching failure leaves the games list standing', async () => {
  const ok = phoneCtx();
  ok.S.gogAccount = { connected: true, user_id: '12345' };
  const match = { id: '111', name: 'Alpha Quest', recomp_id: 'alpha-recomp', recomp_name: 'Alpha Quest Recomp', score: 100, strong: true };
  ok.setNext({ gog_owned: gogOwned, gog_matches: [match] });
  await ok.c.act({ dataset: { act: 'ph-gog-games' } });
  assert.deepEqual(plain(ok.calls.invoke.map(([cmd]) => cmd)), ['gog_owned', 'gog_matches']);
  assert.deepEqual(plain(ok.S.gogGames), plain(gogOwned));
  assert.deepEqual(plain(ok.S.gogMatches), { 111: [match] });
  assert.deepEqual(ok.calls.failed, []);

  const bad = phoneCtx();
  bad.S.gogAccount = { connected: true, user_id: '12345' };
  bad.setNext({ gog_owned: gogOwned, gog_matches: new Error('no matches') });
  await bad.c.act({ dataset: { act: 'ph-gog-games' } });
  assert.deepEqual(plain(bad.S.gogGames), plain(gogOwned));
  assert.deepEqual(plain(bad.S.gogMatches), {});
  assert.deepEqual(bad.calls.failed, []);
});

test('tapping Connect on the phone\'s GOG field calls gog_set with the pasted code and keeps the connected state it answered', async () => {
  const { c, S, calls, inputs, setNext } = phoneCtx();
  inputs['#ph-gog-code'] = { value: '  a-code  ' };
  setNext({ gog_set: { connected: true, user_id: '12345' } });
  await c.act({ dataset: { act: 'ph-gog-save' } });
  assert.deepEqual(plain(calls.invoke), [['gog_set', { code: 'a-code' }]]);
  assert.deepEqual(plain(S.gogAccount), { connected: true, user_id: '12345' });
  assert.equal(S.gogGames, null);
  assert.deepEqual(plain(calls.toasts), [['Connected to GOG as 12345.', false]]);
});

test('the phone\'s GOG sign-in row opens GOG\'s official sign-in page', async () => {
  const { c, calls } = phoneCtx();
  await c.act({ dataset: { act: 'ph-gog-open' } });
  assert.equal(calls.invoke.length, 1);
  assert.equal(calls.invoke[0][0], 'open_url');
  assert.match(calls.invoke[0][1].url, /^https:\/\/auth\.gog\.com\/auth\?client_id=/);
});

const epicOwned = [
  { id: 'ue:cat1', name: 'Alpha Quest' },
  { id: 'ue:cat2', name: 'Beta Quest' },
];

test('phone Settings shows the experimental Epic sign-in and code field, with no games actions until connected', () => {
  const { c, calls } = phoneCtx();
  const html = c.viewSettings();
  assert.match(html, /Experimental\. Connect with a code from Epic's official sign-in page/);
  assert.match(html, /data-act="ph-epic-open">Open Epic Sign-In<\/button>/);
  assert.match(html, /id="ph-epic-code" type="text" autocomplete="off"/);
  assert.match(html, /data-act="ph-epic-save">Connect<\/button>/);
  assert.doesNotMatch(html, /ph-epic-games|ph-epic-disconnect|id="ph-epic-q"|Show My Epic Games/);
  // The old Epic store link is gone: no store page is offered on its own any more.
  assert.doesNotMatch(html, /Open Epic Games Store/);
  assert.deepEqual(calls.invoke, []);
});

test('with Epic connected and its games loaded, a matched phone row offers its recomp and no copy button, and tapping it opens the recomp', async () => {
  const { c, S, calls } = phoneCtx();
  S.epicAccount = { connected: true, account_id: 'acct-1', name: 'Player One' };
  S.epicGames = epicOwned;
  S.epicMatches = { 'ue:cat1': [{ id: 'ue:cat1', name: 'Alpha Quest', recomp_id: 'alpha-recomp', recomp_name: 'Alpha Quest Recomp', score: 100, strong: true }] };
  S.__visibleApps = [{ id: 'alpha-recomp', name: 'Alpha Quest Recomp' }];
  const html = c.viewSettings();
  assert.match(html, /Connected to Epic as Player One\./);
  assert.match(html, /data-act="ph-epic-disconnect"/);
  assert.match(html, /id="ph-epic-q"/);
  assert.match(html, /data-act="ph-epic-recomp" data-id="alpha-recomp">Recomp: Alpha Quest Recomp · 100\/100<\/button>/);
  // No local-copy button for Epic on the phone either, and no Epic download offered.
  assert.doesNotMatch(html, /epic-copy|Use Your Epic Copy|steam-copy/);
  assert.equal((html.match(/data-act="ph-epic-recomp"/g) || []).length, 1);
  await c.act({ dataset: { act: 'ph-epic-recomp', id: 'alpha-recomp' } });
  assert.deepEqual(calls.opened, ['alpha-recomp']);
  assert.deepEqual(calls.invoke, []);
});

test('the phone loads Epic matches separately, so a matching failure leaves the games list standing', async () => {
  const ok = phoneCtx();
  ok.S.epicAccount = { connected: true, account_id: 'acct-1', name: 'Player One' };
  const match = { id: 'ue:cat1', name: 'Alpha Quest', recomp_id: 'alpha-recomp', recomp_name: 'Alpha Quest Recomp', score: 100, strong: true };
  ok.setNext({ epic_owned: epicOwned, epic_matches: [match] });
  await ok.c.act({ dataset: { act: 'ph-epic-games' } });
  assert.deepEqual(plain(ok.calls.invoke.map(([cmd]) => cmd)), ['epic_owned', 'epic_matches']);
  assert.deepEqual(plain(ok.S.epicGames), plain(epicOwned));
  assert.deepEqual(plain(ok.S.epicMatches), { 'ue:cat1': [match] });
  assert.deepEqual(ok.calls.failed, []);

  const bad = phoneCtx();
  bad.S.epicAccount = { connected: true, account_id: 'acct-1', name: 'Player One' };
  bad.setNext({ epic_owned: epicOwned, epic_matches: new Error('no matches') });
  await bad.c.act({ dataset: { act: 'ph-epic-games' } });
  assert.deepEqual(plain(bad.S.epicGames), plain(epicOwned));
  assert.deepEqual(plain(bad.S.epicMatches), {});
  assert.deepEqual(bad.calls.failed, []);
});

test('tapping Connect on the phone\'s Epic field calls epic_set with the pasted code and keeps the connected state it answered', async () => {
  const { c, S, calls, inputs, setNext } = phoneCtx();
  inputs['#ph-epic-code'] = { value: '  {"authorizationCode":"a-code"}  ' };
  setNext({ epic_set: { connected: true, account_id: 'acct-1', name: 'Player One' } });
  await c.act({ dataset: { act: 'ph-epic-save' } });
  assert.deepEqual(plain(calls.invoke), [['epic_set', { code: '{"authorizationCode":"a-code"}' }]]);
  assert.deepEqual(plain(S.epicAccount), { connected: true, account_id: 'acct-1', name: 'Player One' });
  assert.equal(S.epicGames, null);
  assert.deepEqual(plain(calls.toasts), [['Connected to Epic as Player One.', false]]);
});

test('the phone\'s Epic sign-in row opens Epic\'s official sign-in page', async () => {
  const { c, calls } = phoneCtx();
  await c.act({ dataset: { act: 'ph-epic-open' } });
  assert.equal(calls.invoke.length, 1);
  assert.equal(calls.invoke[0][0], 'open_url');
  assert.match(calls.invoke[0][1].url, /^https:\/\/www\.epicgames\.com\/id\/login\?redirectUrl=/);
});

test('the GPL credit text is in every language file', () => {
  const dir = path.join(__dirname, '..', 'ui', 'i18n');
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.json'));
  assert.equal(files.length, 22);
  for (const f of files) {
    const data = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    assert.equal(data[GPL_CREDIT], GPL_CREDIT, `${f} is missing the GPL credit`);
  }
});
