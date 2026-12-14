// Android before an install: when the APK (android_size) is bigger than the library's free
// space, the player is asked first and Cancel launches nothing; a size the list doesn't give
// never warns. And the fiche's Size is the build this device downloads (buildSize).
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', f), 'utf8').replace(/\r\n/g, '\n');
const app = read('ui/app.js');

const lineOf = (mark) => {
  const start = app.indexOf(mark);
  assert.ok(start >= 0, mark);
  return app.slice(start, app.indexOf('\n', start));
};
const spanOf = (startMark, endMark) => {
  const start = app.indexOf(startMark);
  const end = app.indexOf(endMark, start);
  assert.ok(start >= 0 && end > start, startMark);
  return app.slice(start, end);
};

const parseSizeLine = lineOf('const parseSize =');
const buildSizeLine = lineOf('const buildSize =');
const lackSrc = spanOf('function androidSpaceLack(', '// "Locate Installed"');
const startSrc = spanOf('async function startInstall(', '// An update to the version the update check found');
// startInstall starts through the downloads line (startDl): nothing moving in these tests,
// so it runs straight away, as before the line existed.
const dlSrc = spanOf('function dlMoving(', 'function pumpDlQ(');

const t = (x) => x;
const tf = (s, vars = {}) => s.replace(/\{(\w+)\}/g, (_, k) => vars[k]);
const fmtB = (b) => `${b}B`;

// androidSpaceLack and buildSize, the real code out of app.js.
function loadPure(S) {
  const src = `${parseSizeLine}\n${buildSizeLine}\n${lackSrc}\nreturn { buildSize, androidSpaceLack };`;
  return new Function('S', 't', 'tf', 'fmtB', src)(S, t, tf, fmtB);
}

const GB = 1073741824;
const androidS = (libs, over = {}) => Object.assign({ os: 'android', libs }, over);

test('the fiche Size is the Android build\'s on Android, the PC build\'s elsewhere', () => {
  const a = { size: '9 GB', android_size: '2 GB' };
  assert.equal(loadPure(androidS([])).buildSize(a), '2 GB');
  assert.equal(loadPure(androidS([], { os: 'windows' })).buildSize(a), '9 GB');
  // No Android size in the list: nothing shows, never the PC build's size in its place.
  assert.equal(loadPure(androidS([])).buildSize({ size: '9 GB' }), '');
});

test('sizes derived from the catalog\'s embedded release assets show and warn', () => {
  // The exact strings the core derives from a static catalog entry's embedded release assets
  // (209715200 bytes Android, 1610612736 bytes Windows: catalog.rs display_size): the entries
  // now carry them, so the fiche and the free-space ask read them instead of showing nothing.
  const a = { size: '1.5 GB', android_size: '200 MB' };
  assert.equal(loadPure(androidS([])).buildSize(a), '200 MB');
  assert.equal(loadPure(androidS([], { os: 'windows' })).buildSize(a), '1.5 GB');
  const f = loadPure(androidS([{ path: '/lib', free: 1, default: true }]));
  assert.match(f.androidSpaceLack(a), /Not enough free space for this game/);
  const roomy = loadPure(androidS([{ path: '/lib', free: 300 * 1024 * 1024, default: true }]));
  assert.equal(roomy.androidSpaceLack(a), '');
});

test('warns when the APK is bigger than the library\'s free space', () => {
  const f = loadPure(androidS([{ path: '/lib', free: 1, default: true }]));
  const lack = f.androidSpaceLack({ android_size: '2 GB', size: '9 GB' });
  assert.match(lack, /Not enough free space for this game/);
  assert.match(lack, new RegExp(`${2 * GB}B`));
  assert.match(lack, /\/lib/);
});

test('no warning when there is room, when the size is unknown, or off Android', () => {
  const roomy = loadPure(androidS([{ path: '/lib', free: 3 * GB, default: true }]));
  assert.equal(roomy.androidSpaceLack({ android_size: '2 GB' }), '');
  const tiny = loadPure(androidS([{ path: '/lib', free: 1, default: true }]));
  // Unknown Android size: the PC build's size must not warn in its place.
  assert.equal(tiny.androidSpaceLack({ size: '9 GB' }), '');
  assert.equal(loadPure(androidS([{ path: '/lib', free: 1, default: true }], { os: 'windows' })).androidSpaceLack({ android_size: '2 GB' }), '');
  // Free space libraries() couldn't read: never a warning on a guess.
  assert.equal(loadPure(androidS([{ path: '/lib', free: null, default: true }])).androidSpaceLack({ android_size: '2 GB' }), '');
});

test('the warning reads the free space of the folder picked for this install', () => {
  const S = androidS([{ path: '/default', free: 100 * GB, default: true }, { path: '/other', free: 1 }]);
  const f = loadPure(S);
  assert.equal(f.androidSpaceLack({ android_size: '2 GB' }), '');
  assert.match(f.androidSpaceLack({ android_size: '2 GB' }, '/other'), /\/other/);
});

// startInstall itself, with the window's other pieces stubbed: the ask, then nothing launches.
function loadStart(S, a, choice, calls) {
  const src = `${parseSizeLine}\n${lackSrc}\n${dlSrc}\n${startSrc}\nreturn startInstall;`;
  const make = new Function('S', 't', 'tf', 'esc', 'fmtB', 'byId', 'subOf', 'parentId', 'gamesOf', 'confirmPack',
    'hasGames', 'badVersion', 'pcLacks', 'loadLibs', 'ask', 'invoke', 'render', 'dlArgs', 'offerSourceTwin', 'fail', 'window', src);
  return make(S, t, tf, (x) => String(x == null ? '' : x), fmtB, () => a, () => null, (x) => x, () => [], async () => true,
    () => false, () => null, () => [], async () => { calls.loaded = (calls.loaded || 0) + 1; },
    async (title, html, buttons) => { calls.ask = { title, html, buttons }; return choice; },
    async (name, args) => { calls.invoke.push([name, args]); }, () => {}, () => {}, async () => { calls.offered = (calls.offered || 0) + 1; return false; }, () => {}, {});
}

const startS = (libs) => ({
  os: 'android', library: {}, settings: { asked_location: true, library_dirs: [], ui: {} },
  libs, jobs: {}, running: new Set(), updates: {}, updStarting: new Set(), paused: {},
});

test('Cancel at the free-space ask launches nothing', async () => {
  const calls = { invoke: [] };
  const S = startS([{ path: '/lib', free: 1, default: true }]);
  const startInstall = loadStart(S, { id: 'g', android_size: '2 GB' }, null, calls);
  await startInstall('g');
  assert.equal(calls.ask.title, 'Not Enough Free Space');
  assert.deepEqual(calls.invoke, []);
  assert.equal(S.jobs.g, undefined);
});

test('Install Anyway at the free-space ask goes ahead', async () => {
  const calls = { invoke: [] };
  const S = startS([{ path: '/lib', free: 1, default: true }]);
  const startInstall = loadStart(S, { id: 'g', android_size: '2 GB' }, 'go', calls);
  await startInstall('g');
  assert.deepEqual(calls.invoke, [['install', { id: 'g', dir: null, tag: null }]]);
  // The install launched, and the original-game offer that follows a first install was made.
  assert.equal(calls.offered, 1);
});

test('unknown size installs without asking, and a waived install is not asked again', async () => {
  const calls = { invoke: [] };
  const S = startS([{ path: '/lib', free: 1, default: true }]);
  const startInstall = loadStart(S, { id: 'g', size: '9 GB' }, null, calls);
  await startInstall('g');
  assert.equal(calls.ask, undefined);
  assert.equal(calls.invoke.length, 1);
  assert.equal(calls.offered, 1);
  // anyway: Android's permission gate resumes the install this way, so no second ask.
  // (Its own S: the first install above is still in jobs, so this one would wait in line.)
  const calls2 = { invoke: [] };
  const start2 = loadStart(startS([{ path: '/lib', free: 1, default: true }]), { id: 'g', android_size: '2 GB' }, null, calls2);
  await start2('g', undefined, undefined, true);
  assert.equal(calls2.ask, undefined);
  assert.equal(calls2.invoke.length, 1);
});
