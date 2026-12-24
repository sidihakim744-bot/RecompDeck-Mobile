// RecompDeck is a fork and runs no server of its own yet: the core says so in get_state's
// "server" (false until a fork server exists, src-tauri/src/net.rs), and every surface that needs
// one stays hidden — accounts and sign-in, cloud saves, achievements, profiles, usage sharing,
// the inbox, reviews, requests. These run the real ui/*.js code with the flag off and check that
// nothing server-shaped is offered or asked for. The surfaces draw again when server turns true:
// the fixtures with server: true in the other test files (want-count, player-card, cloud-all,
// save-upload-percent, manage-tab, no-signin-when-signed-out, phone-bp-cloud, make-achievements-
// shortcuts, star-github) cover that side, and the last test here checks the flag flips it.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');
const app = read('app.js'), account = read('account.js'), achievements = read('achievements.js');
const playerCard = read('player-card.js'), more = read('more.js'), firstrun = read('firstrun.js');
const tv = read('tv.js'), phone = read('phone.js');

// A function out of a source file, by name (indent: a function inside a closure).
const fn = (src, name, indent = '') => src.match(new RegExp(`^${indent}(?:async )?function ${name}\\([^]*?^${indent}}`, 'm'))[0];
// Everything from `start` to the brace that closes the first one after it, out of `src`.
function block(src, start) {
  const at = src.indexOf(start);
  assert.ok(at >= 0, start);
  let i = src.indexOf('{', at), depth = 0;
  for (; i < src.length; i++) {
    if (src[i] === '{') depth++;
    if (src[i] === '}' && --depth === 0) break;
  }
  return src.slice(at, i + 1);
}
// A recording invoke: what the UI would have asked the core for, in order.
function recorder() {
  const asked = [];
  return { asked, invoke: async (cmd, args) => { asked.push([cmd, args]); return {}; } };
}

// ---------- the flag ----------
test('refreshState keeps the core\'s server flag, and S starts without one', () => {
  assert.match(app, /Object\.assign\(S, \{ os: st\.os,[^]*?server: st\.server === true,[^]*?noSound: !!st\.noSound \}\)/);
  assert.match(app, /steam: false, server: false, pc: null/);
});

// ---------- accounts and sign-in ----------
test('loadAccount asks nothing and signs nobody in while there is no server', async () => {
  const start = account.indexOf('async function loadAccount(');
  const end = account.indexOf('// ---------- your reports ----------', start);
  const src = account.slice(start, end);
  const { asked, invoke } = recorder();
  const S = { os: 'android', account: { signedIn: false }, settings: { ui: {} }, saves: {} };
  const loadAccount = new Function('S', 'invoke', `${src}\nreturn loadAccount;`)(S, invoke);
  await loadAccount(false);
  await loadAccount(true);
  assert.deepEqual(asked, []);
  assert.equal(S.account.signedIn, false);
});

test('the sidebar account button stays hidden even with a session from before', () => {
  const b = { hidden: false, innerHTML: '', title: '', classList: { toggle() {} } };
  const S = { account: { signedIn: true, user: { username: 'sam' } }, view: 'home', settings: { ui: {} } };
  const src = `
    const myCard = () => null, avatar = () => 'FACE', reportsUnread = () => false, pfAvatar = () => 'FACE', fmtNum = String;
    ${block(account, 'function renderAccountBits(')}
    return renderAccountBits;`;
  const run = new Function('S', '$', 'window', 't', 'esc', src)(S, () => b, {}, String, String);
  run();
  assert.equal(b.hidden, true);
});

test('signIn starts no session and opens no page', async () => {
  const { asked, invoke } = recorder();
  const signIn = new Function('S', 'invoke', 'inTV', 'modal', `${block(account, 'async function signIn(')}\nreturn signIn;`)({ server: undefined }, invoke, () => false, assert.fail);
  await signIn();
  assert.deepEqual(asked, []);
});

test('the phone\'s avatar button, the way into the account, stays out', () => {
  const S = { account: { signedIn: true, user: { username: 'sam' } } };
  const avatarBtn = new Function('S', 't', 'esc', 'img', 'ic', `${fn(phone, 'avatarBtn', '  ')}\nreturn avatarBtn;`)(S, String, String, () => '', () => '');
  assert.equal(avatarBtn(), '');
});

// ---------- cloud saves ----------
test('the save badge above Play says nothing while there is no server', () => {
  const S = { library: { g: {} }, saveStat: {}, saveNext: {}, savePhase: {}, running: new Set() };
  const src = `
    const parentId = (id) => id, saveIdOf = (id) => id;
    const loadSaveStatus = () => {}, incomingSave = () => null;
    ${fn(account, 'saveBadgeFor')}
    ${fn(account, 'saveBadge')}
    return { saveBadgeFor, saveBadge };`;
  const api = new Function('S', src)(S);
  assert.equal(api.saveBadgeFor('g'), null);
  assert.equal(api.saveBadge({ id: 'g' }), '');
});

test('askCloudAll asks nothing about backing up every game', async () => {
  const calls = [];
  const S = { settings: { ui: {}, setup_done: true }, account: { signedIn: true }, view: 'home' };
  const start = account.indexOf('async function askCloudAll(');
  const end = account.indexOf('window.askCloudAll = askCloudAll;', start);
  const ask = new Function('S', 'cloudAsked', 'document', 'noModal', 'pickCloudAll', 'setCloudAll', 'toast', 't', 'render',
    `${account.slice(start, end)}\nreturn askCloudAll;`)(
    S, false, { body: { classList: { contains: () => false } } }, async () => {},
    async () => { calls.push('asked'); return true; }, async (v) => { calls.push(['set', v]); }, () => {}, String, () => {});
  await ask();
  assert.deepEqual(calls, []);
});

test('before Play checks nothing about the cloud', async () => {
  const { asked, invoke } = recorder();
  const S = { library: { g: { name: 'Game', cloud: true } }, account: { signedIn: true }, settings: { ui: {} } };
  const src = account.slice(account.indexOf('async function beforeCloudPlay('), account.indexOf('async function pickCloudSave('));
  const play = new Function('S', 'invoke', 'toast', 'savesChanged', 'fail', 't', 'tf', `${src}\nreturn beforeCloudPlay;`)(S, invoke, () => {}, () => {}, assert.fail, String, String);
  assert.equal(await play('g'), true);
  assert.deepEqual(asked, []);
});

test('the desktop Saves page keeps this PC\'s copies and drops the cloud card', () => {
  const saves = block(account, 'function pageSaves(');
  assert.match(saves, /const cloudCard = S\.server !== true \? '' : acc\.signedIn/);
  assert.match(saves, /x\.cloudOn === true && S\.server === true \?/);
  assert.match(saves, /\$\{cloudCard \? `<div class="mcs">\$\{pcCard\}\$\{cloudCard\}<\/div>` : pcCard\}/);
});

// ---------- achievements ----------
test('the game page\'s Achievements tab stays out, and comes back with the server', () => {
  const line = achievements.match(/^ {2}window\.achTabs = .*$/m)[0];
  const run = (server) => new Function('window', 'S', 'A', 'byId', 't', `${line}\nreturn window.achTabs;`)({}, { server }, { allowed: true }, (id) => ({ id }), String);
  assert.deepEqual(run(undefined)('g'), []);
  assert.deepEqual(run(false)('g'), []);
  assert.deepEqual(run(true)('g'), [['ach', 'Achievements', '']]);
});

test('the Achievements page draws nothing while there is no server', () => {
  const src = block(achievements, 'window.achPage = () =>');
  const page = new Function('window', 'S', 'A', 'loadStatus', `${src}\nreturn window.achPage;`)({}, { server: undefined }, {}, () => assert.fail('asked the core'));
  assert.equal(page(), '');
});

test('access lets nobody in without asking the core', async () => {
  const { asked, invoke } = recorder();
  const A = { allowed: true };
  const S = { view: 'game' };
  const access = new Function('S', 'A', 'invoke', 'refreshGame', `${fn(achievements, 'access', '  ')}\nreturn access;`)(S, A, invoke, () => {});
  await access(false);
  assert.deepEqual(asked, []);
  assert.equal(A.allowed, false);
});

test('the phone\'s game page keeps its Achievements box out', () => {
  const achBox = new Function('S', 'achAT', 'achSet', 'achData', `${fn(phone, 'achBox', '  ')}\nreturn achBox;`)({ server: undefined }, assert.fail, assert.fail, assert.fail);
  assert.equal(achBox({ id: 'g' }), '');
});

test('Big Picture keeps its Achievements page and game block out', () => {
  const S = { server: undefined };
  const bpAch = new Function('S', 'window', `${fn(phone, 'bpAch', '  ')}\nreturn bpAch;`)(S, {});
  assert.equal(bpAch(), '');
  const bpAchGame = new Function('S', 'window', 'achData', `${fn(phone, 'bpAchGame', '  ')}\nreturn bpAchGame;`)(S, {}, assert.fail);
  assert.equal(bpAchGame({ id: 'g' }), '');
});

test('Big Picture\'s tab bar leaves the Achievements tab out, and takes it back with the server', () => {
  const lines = phone.match(/^  const BP_TABS = \[.*$/m)[0] + '\n' + phone.match(/^  const bpTabs = .*$/m)[0];
  const keys = (server) => new Function('S', 'N_', `${lines}\nreturn bpTabs().map(([k]) => k);`)({ server }, (s) => s);
  assert.ok(!keys(undefined).includes('ach'));
  assert.ok(!keys(false).includes('ach'));
  assert.ok(keys(true).includes('ach'));
  // Saves stays: those copies are this phone's own.
  assert.ok(keys(false).includes('saves'));
});

test('TV\'s tab bar leaves the Achievements tab out, and takes it back with the server', () => {
  const lines = tv.match(/^  const TABS = \[\['home'.*$/m)[0] + '\n' + tv.match(/^  const tvTabs = \(\) => \{[^]*?^  \};/m)[0];
  const keys = (server) => {
    const c = vm.createContext({ S: { server, settings: { ui: {} } }, N_: (s) => s });
    // tvTabs is a const arrow, so it comes back as the script's last expression, not on the context.
    const tvTabs = vm.runInContext(lines + '\ntvTabs', c);
    return tvTabs().map(([k]) => k);
  };
  assert.ok(!keys(undefined).includes('achievements'));
  assert.ok(!keys(false).includes('achievements'));
  assert.ok(keys(true).includes('achievements'));
});

test('TV\'s game page keeps its Achievements block and Reviews row out', () => {
  const achGameTV = new Function('window', 'S', `${fn(tv, 'achGameTV', '  ')}\nreturn achGameTV;`)({}, { server: undefined });
  assert.equal(achGameTV('g'), '');
  const tvRuns = new Function('S', 'scoreOf', 't', `${fn(tv, 'tvRuns', '  ')}\nreturn tvRuns;`)({ server: undefined }, assert.fail, String);
  assert.equal(tvRuns({ id: 'g' }), '');
});

// ---------- profiles ----------
test('the player\'s card is not asked for while there is no server', async () => {
  const { asked, invoke } = recorder();
  const S = { account: { signedIn: true, user: { username: 'sam' } }, prof: { me: null, of: '' } };
  const loadMyCard = new Function('S', 'invoke', 'renderAccountBits', `${fn(playerCard, 'loadMyCard', '  ')}\nreturn loadMyCard;`)(S, invoke, () => {});
  await loadMyCard();
  assert.deepEqual(asked, []);
  assert.equal(S.prof.me, null);
});

// ---------- usage sharing ----------
test('first-time setup leaves out the sharing step, and its privacy link with it', () => {
  const lines = firstrun.match(/^  const STEPS = .*$/m)[0] + '\n' + firstrun.match(/^  const steps = .*$/m)[0];
  const steps = (server) => new Function('S', `${lines}\nreturn steps();`)({ server, account: { signedIn: false } });
  assert.ok(!steps(undefined).includes('data'));
  assert.ok(!steps(false).includes('data'));
  assert.ok(steps(true).includes('data'));
});

test('the phone\'s first-time setup leaves out the share step', () => {
  const lines = phone.match(/^  const FTS_ALL = \[.*$/m)[0] + '\n' + phone.match(/^  const ftsSteps = .*$/m)[0];
  const steps = (server) => new Function('S', `${lines}\nreturn ftsSteps();`)({ server });
  assert.ok(!steps(undefined).includes('share'));
  assert.ok(!steps(false).includes('share'));
  assert.ok(steps(true).includes('share'));
});

test('the sharing question is not asked, and opens no window', () => {
  let windows = 0;
  const S = { settings: { setup_done: true, data_asked: false } };
  const askData = new Function('S', 'modal', 'document', 'window', 'saveSettings', 't', 'esc', `${fn(app, 'askData')}\nreturn askData;`)(
    S, () => { windows++; }, { body: { classList: { contains: () => false } } }, {}, async () => {}, String, String);
  askData();
  assert.equal(windows, 0);
  S.server = true;
  askData();
  assert.equal(windows, 1);
});

test('Big Picture\'s sharing question stays closed', () => {
  let sheets = 0;
  const src = block(tv, 'window.tvAskData = () =>');
  const c = vm.createContext({ TV: { on: true }, sheet: () => { sheets++; }, S: { settings: {} }, t: String, esc: String, saveSettings: async () => {} });
  c.window = c;
  vm.runInContext(src + '\ntvAskData', c);
  assert.equal(c.tvAskData(), true);
  assert.equal(sheets, 0);
});

test('the phone\'s Settings and Big Picture keep the sharing rows and the account row out', () => {
  assert.match(phone, /\$\{S\.server === true \? srow\(t\('Share Usage and Diagnostics'\)/);
  assert.match(phone, /\$\{S\.server === true \? srow\(t\('Share Anonymous Usage Stats'\)/);
  assert.match(phone, /\$\{S\.server === true \? row\(t\('Share Usage and Diagnostics'\)/);
  assert.match(phone, /\$\{S\.server === true \? row\(t\('Share Anonymous Usage Stats'\)/);
  assert.match(phone, /\$\{S\.server === true && user \? `<button type="button" class="ph-panel ph-set link ph-press" data-sub="account"/);
  assert.match(phone, /\$\{S\.server === true \? `<div class="ph-panel ph-set" data-key="rev">/);
});

test('desktop Settings keeps the sharing rows, the account and reviews sections and the community row out', () => {
  assert.match(app, /const shown = \(k\) => [^\n]*\(\(k !== 'account' && k !== 'reviews'\) \|\| S\.server === true\)/);
  assert.match(app, /\+ \(S\.server === true \? row\(t\('Share usage and diagnostics'\)/);
  assert.match(app, /\+ \(S\.server === true \? group\(t\('Community'\)/);
});

// ---------- the inbox ----------
test('the inbox ("Get it on my PC") does nothing while there is no server', () => {
  assert.match(more, /T\.event\.listen\('inbox', async \(\{ payload \}\) => \{\n {2}if \(S\.server !== true\) return;/);
});

// ---------- reviews ----------
test('no review is asked for after a session', async () => {
  const { asked, invoke } = recorder();
  const S = { library: { g: { tag: 'v1' } }, settings: { ui: {} } };
  const askRun = new Function('S', 'invoke', 't', 'tf', 'reviewAskOn', 'signedIn', 'noModal', `${block(more, 'async function askRun(')}\nreturn askRun;`)(
    S, invoke, String, String, () => true, () => true, async () => {});
  await askRun('g', 700);
  await askRun('g', 700, true);
  assert.deepEqual(asked, []);
});

test('the game page\'s Reviews card stays out', () => {
  const runsCard = new Function('S', `${fn(app, 'runsCard')}\nreturn runsCard;`)({ server: undefined, library: {} });
  assert.equal(runsCard({ id: 'g' }), '');
});

test('the phone\'s game page keeps its Reviews section and Your Reviews sheet out', () => {
  const revSection = new Function('S', 'reviewable', `${fn(phone, 'revSection', '  ')}\nreturn revSection;`)({ server: undefined }, () => true);
  assert.equal(revSection({ id: 'g' }), '');
  let sheets = 0;
  const myRevsSheet = new Function('S', 'sheet', `${fn(phone, 'myRevsSheet', '  ')}\nreturn myRevsSheet;`)({ server: undefined }, () => { sheets++; });
  assert.equal(myRevsSheet(), undefined);
  assert.equal(sheets, 0);
});

// ---------- requests and counts ----------
test('Request a Recomp stays out of Coming Soon, on the desktop and in Big Picture', () => {
  assert.match(app, /const req = S\.server === true \? `<button type="button" class="btn main" data-act="recomp-req">/);
  assert.match(app, /<h2>\$\{esc\(t\('Nothing announced right now'\)\)\}<\/h2>\$\{S\.server === true \? `<p>/);
  assert.match(tv, /const req = S\.server === true \? `<div class="tv-rowview chips">/);
  assert.match(tv, /: S\.server === true \? `<p class="tv-empty">/);
});

test('no want count is asked for', async () => {
  const part = app.match(/^const WANT = \{\};[^]*?^const wantTag = [^\n]*/m)[0];
  const asked = [];
  const S = { view: 'discover' };
  const invoke = async (cmd, args) => { asked.push([cmd, args.id]); return 0; };
  const run = new Function('invoke', 'S', 'refreshGame', 'window', 'document', 'esc', 'tf', 'fmtNum', `${part}; return { wantCount, wantTag };`);
  const api = run(invoke, S, () => {}, {}, { body: { classList: { contains: () => false } } }, (x) => x, (s, v) => s.replace('{n}', v.n), String);
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(api.wantCount('g'), 0);
  assert.equal(api.wantTag(api.wantCount('g')), '');
  assert.deepEqual(asked, []);
});

// ---------- the flag turns them back on ----------
test('with the core\'s server true the surfaces are asked for again', () => {
  // The tabs: the same code, the flag read, and they are back.
  const tabsLine = phone.match(/^  const bpTabs = .*$/m)[0];
  const bp = new Function('S', 'BP_TABS', `${tabsLine}\nreturn bpTabs().map(([k]) => k);`)({ server: true }, [['saves', 'Saves'], ['ach', 'Achievements']]);
  assert.ok(bp.includes('ach'));
  // The badge: with a server it goes on to read this PC's saves (it asks for the status).
  const asked = [];
  const badgeFor = new Function('S', 'parentId', 'saveIdOf', 'loadSaveStatus', `${fn(account, 'saveBadgeFor')}\nreturn saveBadgeFor;`)(
    { server: true, library: { g: {} }, saveStat: {}, saveNext: {}, savePhase: {}, running: new Set() }, (id) => id, (id) => id, (sid) => asked.push(sid));
  badgeFor('g');
  assert.deepEqual(asked, ['g']);
  // The sharing step: back in first-time setup.
  const steps = new Function('S', `${firstrun.match(/^  const STEPS = .*$/m)[0]}\n${firstrun.match(/^  const steps = .*$/m)[0]}\nreturn steps();`)({ server: true, account: { signedIn: false } });
  assert.ok(steps.includes('data'));
});
