// The mobile fork's catalog: Android versions first, the Android badge on the ones that
// have one, the full list one pick away, and no empty catalog when signed out.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', f), 'utf8').replace(/\r\n/g, '\n');
const app = read('ui/app.js');
const phone = read('ui/phone.js');

// hasAndroid, runsOn, the Runs On pick and the Android-only helpers, out of app.js.
function loadApp(S) {
  const start = app.indexOf('const hasAndroid =');
  const end = app.indexOf('// Small marks for those under a cover.', start);
  assert.ok(start >= 0 && end > start);
  const src = app.slice(start, end);
  const make = new Function('S', 'N_', 't', 'esc', `${src}\nreturn { hasAndroid, runsOn, runsPick, androidOnly, fitsAndroidCatalog, androidBadge, runsFits, setRuns };`);
  return make(S, (x) => x, (x) => x, (s) => String(s == null ? '' : s));
}

const androidBySystems = { id: 'a', systems: ['windows', 'android'] };
const androidByAsset = { id: 'b', systems: ['windows'], assets: { android: 'b.apk' } };
const pcOnly = { id: 'c', systems: ['windows', 'linux'], assets: { windows: 'c.zip' } };
const androidS = (over = {}) => Object.assign({ os: 'android', builds: {}, settings: {}, find: {}, library: {} }, over);

test('Android is the Runs On pick by default on Android only', () => {
  const onAndroid = loadApp(androidS());
  assert.equal(onAndroid.runsPick(), 'android');
  assert.equal(onAndroid.androidOnly(), true);
  const onWindows = loadApp(androidS({ os: 'windows' }));
  assert.equal(onWindows.runsPick(), '');
  assert.equal(onWindows.androidOnly(), false);
});

test('by default only recomps with an Android version fit the catalog', () => {
  const f = loadApp(androidS());
  assert.equal(f.fitsAndroidCatalog(androidBySystems), true);
  assert.equal(f.fitsAndroidCatalog(androidByAsset), true);
  assert.equal(f.fitsAndroidCatalog(pcOnly), false);
});

test('picking Any brings back the full list, and Android narrows it again', async () => {
  const S = androidS();
  const f = loadApp(S);
  await f.setRuns('');
  assert.equal(f.runsPick(), '');
  assert.equal(f.fitsAndroidCatalog(pcOnly), true);
  await f.setRuns('android');
  assert.equal(f.fitsAndroidCatalog(pcOnly), false);
  assert.equal(f.fitsAndroidCatalog(androidByAsset), true);
});

test('the Android badge is there exactly when hasAndroid is', () => {
  const f = loadApp(androidS());
  assert.match(f.androidBadge(androidBySystems), /class="tag adb">Android<\/span>/);
  assert.match(f.androidBadge(androidByAsset), /Android/);
  assert.equal(f.androidBadge(pcOnly), '');
});

test('runsOn and hasAndroid tell the same Android story', () => {
  const S = androidS({ builds: { d: true } });
  const f = loadApp(S);
  assert.deepEqual(f.runsOn(androidBySystems), ['windows', 'android']);
  assert.equal(f.runsOn(pcOnly).includes('android'), false);
  assert.equal(f.runsFits(pcOnly, 'android'), f.hasAndroid(pcOnly));
  assert.equal(f.runsFits(androidByAsset, 'android'), true);
  // Found by a build check, with nothing in the list: still an Android version.
  const checked = { id: 'd', systems: [] };
  assert.equal(f.hasAndroid(checked), true);
  assert.equal(f.runsOn(checked).includes('android'), true);
});

test('a tester-gate answer keeps its reason for the next sign-in', async () => {
  // From the catalog timeout helper on: loadCatalog races the ask against it, so the real
  // helper has to be in the slice or the rejected ask is never handled.
  const start = app.indexOf('const CATALOG_WAIT_MS = ');
  const end = app.indexOf('// Android: the Library follows', start);
  assert.ok(start >= 0 && end > start);
  const S = { cat: null, offline: false, owned: {}, library: {}, builds: {} };
  const make = new Function('S', 'invoke', 'ownedHere', 'uniq', 'thumbOf', 'tileThumb', 'catalogArt', 'webUrl', 'setTimeout', 'clearTimeout', 'window',
    `${app.slice(start, end)}\nreturn loadCatalog;`);
  const loadCatalog = make(S, async () => { throw new Error('unreachable'); }, (x) => x, (x) => x, (x) => x, () => 160, () => '', (x) => x, setTimeout, clearTimeout, {});
  const gate = new Error('Android games are only open to testers for now. Sign in with your tester account.');
  // Empty retry list, as in catalog-timeout: this one is about the gate state, and the
  // automatic retries (which would otherwise keep asking on their own) are tested there.
  await loadCatalog(false, Promise.reject(gate), undefined, []);
  assert.deepEqual(S.cat.apps, []);
  assert.match(S.listGate, /only open to testers/);
  assert.equal(S.offline, false);
});

test('a tester gate stops the catalog retry until the sign-in that clears it', () => {
  const start = app.indexOf('const CATALOG_WAIT_MS = ');
  const end = app.indexOf('// Android: the Library follows', start);
  assert.ok(start >= 0 && end > start);
  const scheduled = [];
  const S = { cat: { apps: [] }, listGate: 'Android games are only open to testers for now.' };
  const make = new Function('S', 'invoke', 'ownedHere', 'uniq', 'thumbOf', 'tileThumb', 'catalogArt', 'webUrl', 'setTimeout', 'clearTimeout', 'window',
    `${app.slice(start, end)}\nreturn { catalogRetrySoon };`);
  const { catalogRetrySoon } = make(S, async () => { throw new Error('unreachable'); }, (x) => x, (x) => x, (x) => x, () => 160, () => '', (x) => x,
    (fn, ms) => { scheduled.push(ms); return scheduled.length; }, () => {}, {});
  catalogRetrySoon(undefined, [1234]);
  assert.deepEqual(scheduled, []);
  S.listGate = '';
  catalogRetrySoon(undefined, [1234]);
  assert.deepEqual(scheduled, [1234]);
});

test('the phone pool starts on Android versions and the toggle brings back the full list', async () => {
  const S = androidS();
  const f = loadApp(S);
  const list = [androidBySystems, pcOnly, { id: 's', systems: ['android'], soon: true }];
  const start = phone.indexOf('let poolMemo = null;');
  const end = phone.indexOf('// ---------- PC Discovery ----------', start);
  assert.ok(start >= 0 && end > start);
  const make = new Function('S', 'ui', 'index', 'hiddenSet', 'oneEach', 'visible', 'byId', 'forOS',
    'fitsAndroidCatalog', 'androidOnly', 'runsPick', `${phone.slice(start, end)}\nreturn pool;`);
  const pool = make(S, () => ({}), () => ({}), () => new Set(), (x) => x, () => list,
    (id) => list.find((a) => a.id === id),
    (a) => (a.systems || []).includes('android') || !!(a.assets && a.assets.android),
    f.fitsAndroidCatalog, f.androidOnly, f.runsPick);
  assert.deepEqual(pool().map((a) => a.id), ['a']);
  await f.setRuns('');
  assert.deepEqual(pool().map((a) => a.id), ['a', 'c']);
});

test('a phone card carries the Android badge only with an Android version', () => {
  const f = loadApp(androidS());
  const line = phone.split('\n').find((l) => l.includes('const card = (a, sub) =>'));
  assert.ok(line);
  const make = new Function('esc', 't', 'coverBox', 'listLine', 'hasAndroid', 'twinsBadgeHtml', 'twinsAriaSuffix', `${line}\nreturn card;`);
  const card = make((s) => String(s), (s) => s, () => '<cover>', () => 'sub', f.hasAndroid, () => '', () => '');
  assert.match(card(Object.assign({ name: 'A' }, androidBySystems)), /ph-tag dark adb">Android<\/span>/);
  assert.doesNotMatch(card(Object.assign({ name: 'C' }, pcOnly)), /adb/);
});
