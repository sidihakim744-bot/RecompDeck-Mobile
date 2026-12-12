const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');
const fn = (src, name) => src.match(new RegExp(`^function ${name}\\([^]*?^}`, 'm'))[0];

// Settings → Download sources → Game accounts (optional), drawn from the real file. The core
// answers are fixtures here; nothing renders by asking for them.
function context(s) {
  const calls = [];
  const c = vm.createContext({
    S: s || {},
    t: (x) => x,
    tf: (x, values) => x.replace(/\{(\w+)\}/g, (_, k) => values[k]),
    esc: String,
    invoke: async (command, args) => { calls.push([command, args]); return null; },
  });
  c.calls = calls;
  c.group = (title, body) => `<section><h3>${title}</h3>${body}</section>`;
  c.row = (b, sub, ctl) => `<div class="set-row"><b>${b}</b><span>${sub}</span>${ctl}</div>`;
  // The catalog answers the real file's helpers need, as fixtures on S: what visible()
  // would show, each version group's lead, and an app lookup. None of it renders by
  // asking the core.
  c.visible = () => c.S.__visibleApps || [];
  c.all = () => c.S.__visibleApps || [];
  c.verGroup = (a) => (a && a._group) || null;
  c.leadOf = (g, among) => (among && among.length ? among : g.list).find((x) => x.id === g.pick) || (among && among.length ? among : g.list)[0];
  c.byId = (id) => (c.S.__visibleApps || []).find((a) => a.id === id) || null;
  vm.runInContext(['steamGamesFiltered', 'steamAchievementsHtml', 'steamTrailersHtml', 'recompForKey', 'steamRecompFor', 'gameAccountsGroup'].map((name) => fn(app, name)).join('\n'), c);
  return c;
}

const owned = [
  { appid: 570, name: 'Dota 2', playtime_hours: 3, icon: 'dota.png' },
  { appid: 400, name: 'Portal', playtime_hours: 12.4, icon: 'portal.png' },
  { appid: 220, name: 'Half-Life 2', playtime_hours: 12.4, icon: '' },
];

test('disconnected, the Steam card has its fields and key link, and no game actions', () => {
  const c = context({});
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /<h3>Game accounts \(optional\)<\/h3>/);
  assert.match(html, /id="steam-key" type="password" autocomplete="off"/);
  assert.match(html, /id="steam-id"[^>]*placeholder="SteamID64"/);
  assert.match(html, /data-act="steam-save">Save<\/button>/);
  assert.match(html, /data-act="steam-apikey">Get a Steam API Key<\/button>/);
  assert.match(html, /Your Steam password is never asked for\./);
  assert.doesNotMatch(html, /steam-play|steam-install|steam-trailers|steam-achievements|steam-games|steam-disconnect/);
});

test('opening the card makes no steam_*, gog_* or epic_* call at all', () => {
  const c = context({});
  c.gameAccountsGroup(c.group, c.row);
  c.gameAccountsGroup(c.group, c.row);
  assert.deepEqual(c.calls, []);
});

test('disconnected, the Epic card has its sign-in page button and code field, and no game actions', () => {
  const c = context({});
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /Experimental\. Connect with a code from Epic's official sign-in page to list your Epic games here\. Unofficial and may stop working without notice\. Your password is never asked for\./);
  assert.match(html, /data-act="epic-open">Open Epic Sign-In<\/button>/);
  assert.match(html, /id="epic-code" type="text" autocomplete="off"/);
  assert.match(html, /data-act="epic-save">Connect<\/button>/);
  assert.match(html, /Your password is never asked for\./);
  assert.doesNotMatch(html, /epic-games|epic-disconnect|id="epic-games-q"/);
  assert.doesNotMatch(html, /data-act="open"/);
  assert.deepEqual(c.calls, []);
});

test('disconnected, the GOG card has its sign-in page button and code field, and no game actions', () => {
  const c = context({});
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /Experimental\. Connect with a code from GOG's official sign-in page to list your GOG games here\. Unofficial and may stop working without notice\. Your password is never asked for\./);
  assert.match(html, /data-act="gog-open">Open GOG Sign-In<\/button>/);
  assert.match(html, /id="gog-code" type="text" autocomplete="off"/);
  assert.match(html, /data-act="gog-save">Connect<\/button>/);
  assert.match(html, /Your password is never asked for\./);
  assert.doesNotMatch(html, /gog-games|gog-disconnect|id="gog-games-q"/);
  assert.doesNotMatch(html, /data-act="open"/);
});

test('connected, the GOG card shows its user and offers the games list, without games yet', () => {
  const c = context({ gogAccount: { connected: true, user_id: '12345' } });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /Connected as 12345\./);
  assert.match(html, /data-act="gog-games">Show My GOG Games<\/button>/);
  assert.match(html, /data-act="gog-disconnect">Disconnect<\/button>/);
  assert.doesNotMatch(html, /id="gog-games-q"/);
});

const gogOwned = [
  { id: '222', name: 'Beta Quest' },
  { id: '111', name: 'Alpha Quest' },
  { id: '333', name: '333' },
];

test('the same filter sorts GOG games by name and matches their product id', () => {
  const c = context({});
  // No hours played on GOG games: the name decides, and the untitled game's id-as-name sorts first.
  assert.deepEqual(c.steamGamesFiltered(gogOwned, '').map((g) => g.id), ['333', '111', '222']);
  assert.deepEqual(c.steamGamesFiltered(gogOwned, 'alpha').map((g) => g.id), ['111']);
  assert.deepEqual(c.steamGamesFiltered(gogOwned, '222').map((g) => g.id), ['222']);
  assert.equal(c.steamGamesFiltered(gogOwned, 'zelda').length, 0);
});

test('with GOG games loaded, a matched game offers its recomp and no copy button, filtered locally', () => {
  const recomp = { id: 'alpha-recomp', name: 'Alpha Quest Recomp' };
  const c = context({
    gogAccount: { connected: true, user_id: '12345' },
    gogGames: gogOwned,
    gogMatches: { 111: [{ id: '111', name: 'Alpha Quest', recomp_id: 'alpha-recomp', recomp_name: 'Alpha Quest Recomp', score: 100, strong: true, field: 'game', query: 'Alpha Quest' }] },
    __visibleApps: [recomp],
  });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /id="gog-games-q"/);
  assert.match(html, /data-act="open" data-id="alpha-recomp">Recomp: Alpha Quest Recomp · 100\/100<\/button>/);
  // No local-copy button for GOG: finding a GOG install is not offered from here.
  assert.doesNotMatch(html, /gog-copy|Use Your GOG Copy|steam-copy/);
  // Beta Quest and the untitled 333 have no match: no recomp button on their rows.
  assert.equal((html.match(/data-act="open"/g) || []).length, 1);
  assert.equal(c.recompForKey('222', c.S.gogMatches), null);
  assert.equal(c.recompForKey('111', null), null);
  // The filter narrows the list locally.
  const filtered = context({
    gogAccount: { connected: true, user_id: '12345' },
    gogGames: gogOwned,
    gogGamesQ: 'beta',
    __visibleApps: [recomp],
  });
  const fhtml = filtered.gameAccountsGroup(filtered.group, filtered.row);
  assert.match(fhtml, /Beta Quest/);
  assert.doesNotMatch(fhtml, /Alpha Quest/);
});

test('after a GOG disconnect, the card is back to its sign-in fields and no games', () => {
  const c = context({
    gogAccount: { connected: true, user_id: '12345' },
    gogGames: gogOwned,
    gogMatches: {},
  });
  assert.match(c.gameAccountsGroup(c.group, c.row), /Show My GOG Games|Alpha Quest/);
  // The reset the disconnect action makes to the session state.
  c.S.gogAccount = { connected: false, user_id: '' };
  c.S.gogGames = null; c.S.gogGamesQ = ''; c.S.gogMatches = {};
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /id="gog-code" type="text"/);
  assert.match(html, /data-act="gog-open">Open GOG Sign-In<\/button>/);
  assert.doesNotMatch(html, /gog-games|gog-disconnect|Alpha Quest/);
  assert.deepEqual(c.calls, []);
});

test('connected, the Epic card shows its account and offers the games list, without games yet', () => {
  const c = context({ epicAccount: { connected: true, account_id: 'acct-1', name: 'Player One' } });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /Connected to Epic as Player One\./);
  assert.match(html, /data-act="epic-games">Show My Epic Games<\/button>/);
  assert.match(html, /data-act="epic-disconnect">Disconnect<\/button>/);
  assert.doesNotMatch(html, /id="epic-games-q"/);
});

const epicOwned = [
  { id: 'ue:cat2', name: 'Beta Quest' },
  { id: 'ue:cat1', name: 'Alpha Quest' },
  { id: 'ue:cat3', name: 'ue:cat3' },
];

test('the same filter sorts Epic games by name and matches their namespace key', () => {
  const c = context({});
  assert.deepEqual(c.steamGamesFiltered(epicOwned, '').map((g) => g.id), ['ue:cat1', 'ue:cat2', 'ue:cat3']);
  assert.deepEqual(c.steamGamesFiltered(epicOwned, 'alpha').map((g) => g.id), ['ue:cat1']);
  assert.deepEqual(c.steamGamesFiltered(epicOwned, 'ue:cat2').map((g) => g.id), ['ue:cat2']);
  assert.equal(c.steamGamesFiltered(epicOwned, 'zelda').length, 0);
});

test('with Epic games loaded, a matched game offers its recomp and no copy button, filtered locally', () => {
  const recomp = { id: 'alpha-recomp', name: 'Alpha Quest Recomp' };
  const c = context({
    epicAccount: { connected: true, account_id: 'acct-1', name: 'Player One' },
    epicGames: epicOwned,
    epicMatches: { 'ue:cat1': [{ id: 'ue:cat1', name: 'Alpha Quest', recomp_id: 'alpha-recomp', recomp_name: 'Alpha Quest Recomp', score: 100, strong: true, field: 'game', query: 'Alpha Quest' }] },
    __visibleApps: [recomp],
  });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /id="epic-games-q"/);
  assert.match(html, /data-act="open" data-id="alpha-recomp">Recomp: Alpha Quest Recomp · 100\/100<\/button>/);
  // No local-copy button for Epic, and no Epic download offered from here.
  assert.doesNotMatch(html, /epic-copy|Use Your Epic Copy|steam-copy/);
  // Beta Quest and the untitled ue:cat3 have no match: no recomp button on their rows.
  assert.equal((html.match(/data-act="open"/g) || []).length, 1);
  assert.equal(c.recompForKey('ue:cat2', c.S.epicMatches), null);
  assert.equal(c.recompForKey('ue:cat1', null), null);
  // The filter narrows the list locally.
  const filtered = context({
    epicAccount: { connected: true, account_id: 'acct-1', name: 'Player One' },
    epicGames: epicOwned,
    epicGamesQ: 'beta',
    __visibleApps: [recomp],
  });
  const fhtml = filtered.gameAccountsGroup(filtered.group, filtered.row);
  assert.match(fhtml, /Beta Quest/);
  assert.doesNotMatch(fhtml, /Alpha Quest/);
});

test('after an Epic disconnect, the card is back to its sign-in fields and no games', () => {
  const c = context({
    epicAccount: { connected: true, account_id: 'acct-1', name: 'Player One' },
    epicGames: epicOwned,
    epicMatches: {},
  });
  assert.match(c.gameAccountsGroup(c.group, c.row), /Show My Epic Games|Alpha Quest/);
  // The reset the disconnect action makes to the session state.
  c.S.epicAccount = { connected: false, account_id: '', name: '' };
  c.S.epicGames = null; c.S.epicGamesQ = ''; c.S.epicMatches = {};
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /id="epic-code" type="text"/);
  assert.match(html, /data-act="epic-open">Open Epic Sign-In<\/button>/);
  assert.doesNotMatch(html, /epic-games|epic-disconnect|Alpha Quest/);
  assert.deepEqual(c.calls, []);
});

test('connected, the card shows the SteamID and offers the games list, without Play yet', () => {
  const c = context({ steamAccount: { connected: true, steam_id: '76561198000000001' } });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /Connected as 76561198000000001\./);
  assert.match(html, /data-act="steam-games">Show My Steam Games<\/button>/);
  assert.match(html, /data-act="steam-disconnect">Disconnect<\/button>/);
  assert.doesNotMatch(html, /data-act="steam-play"/);
  // The SteamID pre-fills its field; it is public, never hidden.
  assert.match(html, /id="steam-id"[^>]*value="76561198000000001"/);
});

test('the filter sorts most-played first and matches the name or the appid', () => {
  const c = context({});
  assert.deepEqual(c.steamGamesFiltered(owned, '').map((g) => g.appid), [220, 400, 570]);
  assert.deepEqual(c.steamGamesFiltered(owned, 'HALF').map((g) => g.appid), [220]);
  assert.deepEqual(c.steamGamesFiltered(owned, '570').map((g) => g.appid), [570]);
  assert.equal(c.steamGamesFiltered(owned, 'zelda').length, 0);
  assert.equal(c.steamGamesFiltered(null, '').length, 0);
  // The caller's list keeps its own order.
  assert.deepEqual(owned.map((g) => g.appid), [570, 400, 220]);
});

test('with games loaded, each has Play, Install, Trailers and Achievements, filtered locally', () => {
  const c = context({ steamAccount: { connected: true, steam_id: '76561198000000001' }, steamGames: owned, steamGamesQ: 'l' });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /id="steam-games-q"/);
  // 'l' leaves Half-Life 2 and Portal, most-played first; Dota 2 is filtered out.
  assert.ok(html.indexOf('Half-Life 2') < html.indexOf('Portal'));
  assert.doesNotMatch(html, /Dota 2/);
  for (const act of ['steam-play', 'steam-install', 'steam-trailers', 'steam-achievements']) assert.match(html, new RegExp(`data-act="${act}" data-appid="220"`));
  assert.match(html, /<img width="32" height="32" src="portal\.png"/);
  assert.match(html, /12 hours played/);
});

test('a matched game offers its recomp and the installed Steam copy, beside the four actions', () => {
  const recomp = { id: 'hl2-recomp', name: 'Half-Life 2 Recomp' };
  const c = context({
    steamAccount: { connected: true, steam_id: '76561198000000001' },
    steamGames: owned,
    steamMatches: { 220: [{ appid: 220, name: 'Half-Life 2', recomp_id: 'hl2-recomp', recomp_name: 'Half-Life 2 Recomp', score: 100, strong: true, field: 'game', query: 'Half-Life 2' }] },
    __visibleApps: [recomp],
  });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /data-act="open" data-id="hl2-recomp">Recomp: Half-Life 2 Recomp · 100\/100<\/button>/);
  assert.match(html, /data-act="steam-copy" data-appid="220" data-id="hl2-recomp">Use Your Steam Copy<\/button>/);
  for (const act of ['steam-play', 'steam-install', 'steam-trailers', 'steam-achievements']) assert.match(html, new RegExp(`data-act="${act}" data-appid="220"`));
  // Portal and Dota 2 have no match: no recomp button on their rows.
  assert.doesNotMatch(html, /data-appid="400"[^>]*>Use Your Steam Copy/);
  assert.equal((html.match(/data-act="open"/g) || []).length, 1);
  assert.equal(c.steamRecompFor(400, c.S.steamMatches), null);
  assert.equal(c.steamRecompFor(220, null), null);
});

test('on Android the matched recomp is offered but its Steam copy is not', () => {
  // This desktop window can run on an Android tablet, which has no Steam library folder to
  // point at, so the guard is the OS, not the screen: open stays, steam-copy goes.
  const recomp = { id: 'hl2-recomp', name: 'Half-Life 2 Recomp' };
  const c = context({
    os: 'android',
    steamAccount: { connected: true, steam_id: '76561198000000001' },
    steamGames: owned,
    steamMatches: { 220: [{ appid: 220, name: 'Half-Life 2', recomp_id: 'hl2-recomp', recomp_name: 'Half-Life 2 Recomp', score: 100, strong: true, field: 'game', query: 'Half-Life 2' }] },
    __visibleApps: [recomp],
  });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /data-act="open" data-id="hl2-recomp">Recomp: Half-Life 2 Recomp · 100\/100<\/button>/);
  assert.doesNotMatch(html, /steam-copy|Use Your Steam Copy/);
});

test('matches fold to one version per game, the one its page opens on', () => {
  const v1 = { id: 'quest-v1', name: 'Quest Recomp' };
  const v2 = { id: 'quest-v2', name: 'Quest Recomp II' };
  const g = { id: 'quest-title', pick: 'quest-v1', list: [v1, v2] };
  v1._group = g; v2._group = g;
  const c = context({
    steamAccount: { connected: true, steam_id: '76561198000000001' },
    steamGames: owned,
    steamMatches: { 220: [
      { appid: 220, name: 'Half-Life 2', recomp_id: 'quest-v2', recomp_name: 'Quest Recomp II', score: 100, strong: true },
      { appid: 220, name: 'Half-Life 2', recomp_id: 'quest-v1', recomp_name: 'Quest Recomp', score: 90, strong: true },
    ] },
    __visibleApps: [v1, v2],
  });
  const html = c.gameAccountsGroup(c.group, c.row);
  // Both versions matched, but the row offers the game once, on its lead version.
  assert.equal((html.match(/data-act="open" data-id="quest-/g) || []).length, 1);
  assert.match(html, /data-act="open" data-id="quest-v1">Recomp: Quest Recomp · 100\/100<\/button>/);
  assert.match(html, /data-act="steam-copy" data-appid="220" data-id="quest-v1">Use Your Steam Copy<\/button>/);
});

test('a match the catalog would hide, or a Coming Soon one, is passed over for a visible recomp', () => {
  const soon = { id: 'soon-recomp', name: 'Soon Recomp', soon: true };
  const shown = { id: 'shown-recomp', name: 'Shown Recomp' };
  const c = context({
    steamAccount: { connected: true, steam_id: '76561198000000001' },
    steamGames: owned,
    steamMatches: { 220: [
      // Not in __visibleApps: visible() already took this one out (hidden, custom).
      { appid: 220, name: 'Half-Life 2', recomp_id: 'hidden-recomp', recomp_name: 'Hidden Recomp', score: 100, strong: true },
      { appid: 220, name: 'Half-Life 2', recomp_id: 'soon-recomp', recomp_name: 'Soon Recomp', score: 95, strong: true },
      { appid: 220, name: 'Half-Life 2', recomp_id: 'shown-recomp', recomp_name: 'Shown Recomp', score: 80, strong: true },
    ] },
    __visibleApps: [soon, shown],
  });
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /data-act="open" data-id="shown-recomp">Recomp: Shown Recomp · 80\/100<\/button>/);
  assert.doesNotMatch(html, /Hidden Recomp ·|Soon Recomp ·/);
  // When nothing visible is left, there is no button at all.
  const none = context({
    steamAccount: { connected: true, steam_id: '76561198000000001' },
    steamGames: owned,
    steamMatches: { 220: [{ appid: 220, name: 'Half-Life 2', recomp_id: 'hidden-recomp', recomp_name: 'Hidden Recomp', score: 100, strong: true }] },
    __visibleApps: [shown],
  });
  assert.doesNotMatch(none.gameAccountsGroup(none.group, none.row), /data-act="(open|steam-copy)"/);
});

test('the achievements view counts unlocked of total and names each one', () => {
  const c = context({});
  const html = c.steamAchievementsHtml({
    unlocked: 2, total: 5,
    items: [
      { name: 'First Step', unlocked: true, icon: 'first.png' },
      { name: 'Boss Fight', unlocked: false, icon: '' },
    ],
  });
  assert.match(html, /2 of 5 Achievements Unlocked/);
  assert.match(html, /<b>First Step<\/b><small>Unlocked<\/small>/);
  assert.match(html, /<b>Boss Fight<\/b><small>Locked<\/small>/);
  assert.match(html, /<img width="32" height="32" src="first\.png"/);
});

test('no achievements answer is an empty view, not an error', () => {
  const c = context({});
  const html = c.steamAchievementsHtml(null);
  assert.match(html, /0 of 0 Achievements Unlocked/);
  assert.match(html, /No Achievements Listed\./);
});

test('trailers start on the first video, the rest as clickable thumbnails', () => {
  const c = context({});
  const html = c.steamTrailersHtml({
    name: 'Portal', short_description: 'A puzzle game.',
    movies: [
      { name: 'Launch', mp4: 'https://example.com/a.mp4', poster: 'https://example.com/a.jpg' },
      { name: 'Gameplay', mp4: 'https://example.com/b.mp4', poster: 'https://example.com/b.jpg' },
    ],
  });
  assert.match(html, /<video controls[^>]*src="https:\/\/example\.com\/a\.mp4" poster="https:\/\/example\.com\/a\.jpg"><\/video>/);
  assert.match(html, /data-x="trailer" data-src="https:\/\/example\.com\/b\.mp4" data-poster="https:\/\/example\.com\/b\.jpg"/);
  assert.match(html, /<img width="120" src="https:\/\/example\.com\/b\.jpg"/);
});

test('a game with no trailers says so, with no video', () => {
  const c = context({});
  const html = c.steamTrailersHtml({ name: 'Portal', movies: [] });
  assert.match(html, /No Trailers Available\./);
  assert.doesNotMatch(html, /<video/);
});
