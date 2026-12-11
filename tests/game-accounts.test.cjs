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
  vm.runInContext(['steamGamesFiltered', 'steamAchievementsHtml', 'steamTrailersHtml', 'gameAccountsGroup'].map((name) => fn(app, name)).join('\n'), c);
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

test('opening the card makes no steam_* call at all', () => {
  const c = context({});
  c.gameAccountsGroup(c.group, c.row);
  c.gameAccountsGroup(c.group, c.row);
  assert.deepEqual(c.calls, []);
});

test('Epic and GOG are store links, with no field to sign in with', () => {
  const c = context({});
  const html = c.gameAccountsGroup(c.group, c.row);
  assert.match(html, /data-act="epic-open">Open Epic Games Store<\/button>/);
  assert.match(html, /data-act="gog-open">Open GOG<\/button>/);
  assert.match(html, /Connect in the store to download your games in their launcher\. No password or sign-in token is asked for here\./);
  assert.doesNotMatch(html, /id="(epic|gog)/);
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
