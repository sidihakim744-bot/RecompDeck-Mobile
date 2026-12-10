// The audit fixes for sizes and room: Big Picture's Install subtitle is the build this
// device downloads (buildSize, never the PC build's size on Android); the fiche's On Disk
// falls back to the size taken at install when the folder on disk reads 0 (Android's empty
// marker folder); "Smallest First" sorts by that same size on desktop Discover and on the
// phone, unknown sizes last; and the phone's Storage panel and game page show the default
// library's free room ("{free} free") when libraries() has said, nothing when it hasn't.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', f), 'utf8').replace(/\r\n/g, '\n');
const app = read('ui/app.js');
const phone = read('ui/phone.js');
const tv = read('ui/tv.js');

const lineOf = (src, mark) => {
  const start = src.indexOf(mark);
  assert.ok(start >= 0, mark);
  return src.slice(start, src.indexOf('\n', start));
};
const spanOf = (src, startMark, endMark) => {
  const start = src.indexOf(startMark);
  const end = src.indexOf(endMark, start);
  assert.ok(start >= 0 && end > start, startMark);
  return src.slice(start, end);
};

const t = (x) => x;
const tf = (s, vars = {}) => s.replace(/\{(\w+)\}/g, (_, k) => vars[k]);
const fmtB = (b) => `${b}B`;
const esc = (s) => String(s == null ? '' : s);

const parseSizeLine = lineOf(app, 'const parseSize =');
const buildSizeLine = lineOf(app, 'const buildSize =');
const byDlLine = lineOf(app, 'const byDl =');
const byNewLine = lineOf(app, 'const byNew =');
const bySmallestSrc = spanOf(app, 'const bySmallest =', '// Old PC games');
const sortOptsLine = lineOf(app, 'const sortOpts =');

// buildSize, parseSize, byDl, byNew and bySmallest: the real code out of app.js.
function loadSorts(S, prefSort) {
  const sortsLine = lineOf(phone, 'const SORTS =');
  const sortListSrc = spanOf(phone, 'function sortList(list, k = pref.sort()) {', 'const TABS_FIRST');
  const src = `${parseSizeLine}\n${buildSizeLine}\n${byDlLine}\n${byNewLine}\n${bySmallestSrc}\n${sortsLine}\n${sortListSrc}\nreturn { buildSize, bySmallest, SORTS, sortList };`;
  const make = new Function('S', 'N_', 'pref', src);
  return make(S, (x) => x, { sort: () => prefSort });
}

// ---------- 1) Big Picture's Install subtitle ----------

test('Big Picture Install subtitles use buildSize, guarded, never a.size bare', () => {
  const subs = tv.match(/sub: typeof buildSize === 'function' \? buildSize\(a\) : a\.size \|\| ''/g) || [];
  assert.equal(subs.length, 2);
  assert.doesNotMatch(tv, /label: t\('Install'\), sub: a\.size/);
});

test('the size those subtitles show is this device\'s build, and nothing when unknown', () => {
  const android = loadSorts({ os: 'android' }, 'popular');
  const a = { size: '9 GB', android_size: '2 GB' };
  assert.equal(android.buildSize(a), '2 GB');
  assert.equal(android.buildSize({ size: '9 GB' }), '');
  assert.equal(loadSorts({ os: 'windows' }, 'popular').buildSize(a), '9 GB');
});

// ---------- 2) On Disk falls back to inst.size ----------

const statBoxesSrc = spanOf(app, 'function gameStatBoxes(a, inst) {', '// The strip of numbers');
function loadStatBoxes(disk) {
  const make = new Function('S', 't', 'tf', 'esc', 'fmtB', 'fmtNum', 'playersText', 'gsNum', 'scanPill',
    'storeTag', 'storeVersion', 'GS_IC', 'GS_COLORS', 'GS_MEDAL', 'window', 'gameDisk',
    `${statBoxesSrc}\nreturn gameStatBoxes;`);
  return make({ updates: {}, held: {} }, t, tf, esc, fmtB, (n) => String(n), () => '1 player', (x) => x,
    () => '', () => '', () => '', { ver: '', ply: '', ach: '', disk: '' }, [], '', {}, () => disk);
}
const onDisk = (boxes) => boxes.find((b) => b[1] === 'On Disk')[2];
const gameA = { id: 'g', players: 0 };

test('On Disk shows the size taken at install when the folder on disk reads 0', () => {
  assert.equal(onDisk(loadStatBoxes(0)(gameA, { size: 2048 })), '2048B');
});

test('a measured on-disk size wins over the install-time size', () => {
  assert.equal(onDisk(loadStatBoxes(4096)(gameA, { size: 2048 })), '4096B');
  assert.equal(onDisk(loadStatBoxes(4096)(gameA, {})), '4096B');
});

test('On Disk shows nothing when neither size is known', () => {
  assert.equal(onDisk(loadStatBoxes(0)(gameA, {})), '—');
  assert.equal(onDisk(loadStatBoxes(undefined)(gameA, {})), '—');
});

// ---------- 4) Smallest First ----------

const sized = [
  { id: 'beta', name: 'Beta', android_size: '2 GB', size: '9 GB', downloads: 10 },
  { id: 'alpha', name: 'Alpha', android_size: '500 MB', size: '1 GB', downloads: 1 },
  { id: 'gamma', name: 'Gamma', downloads: 999 },
  { id: 'delta', name: 'Delta', android_size: '2 GB', size: '3 GB', downloads: 50 },
];

test('Smallest First is smallest build first, unknown sizes last, ties by name', () => {
  const f = loadSorts({ os: 'android' }, 'smallest');
  assert.deepEqual(f.sortList(sized, 'smallest').map((a) => a.id), ['alpha', 'beta', 'delta', 'gamma']);
  // The input list is not sorted in place.
  assert.deepEqual(sized.map((a) => a.id), ['beta', 'alpha', 'gamma', 'delta']);
});

test('the phone sort pick offers Smallest First and defaults to it when picked', () => {
  const f = loadSorts({ os: 'android' }, 'smallest');
  assert.ok(f.SORTS.some(([k, n]) => k === 'smallest' && n === 'Smallest First'));
  assert.deepEqual(f.sortList(sized).map((a) => a.id), ['alpha', 'beta', 'delta', 'gamma']);
});

test('the other phone sorts are unchanged', () => {
  const f = loadSorts({ os: 'android' }, 'popular');
  assert.deepEqual(f.sortList(sized, 'popular').map((a) => a.id), ['gamma', 'delta', 'beta', 'alpha']);
  assert.deepEqual(f.sortList(sized, 'az').map((a) => a.id), ['alpha', 'beta', 'delta', 'gamma']);
});

test('on a computer Smallest First reads the PC build\'s size', () => {
  const f = loadSorts({ os: 'windows' }, 'smallest');
  assert.deepEqual(f.sortList(sized, 'smallest').map((a) => a.id), ['alpha', 'delta', 'beta', 'gamma']);
});

test('desktop Discover offers Smallest First and sorts by it', () => {
  const sortOpts = new Function('t', `${sortOptsLine}\nreturn sortOpts;`)(t);
  assert.ok(sortOpts().some(([k, n]) => k === 'smallest' && n === 'Smallest First'));
  assert.match(app, /f\.sort === 'smallest'\) list\.sort\(bySmallest\)/);
});

// ---------- 3) + 5) the free line ----------

const freeLineSrc = spanOf(phone, 'const freeLine = () => {', 'const devName =');
function loadFreeLine(S) {
  const make = new Function('S', 'tf', 'fmtB', `${freeLineSrc}\nreturn freeLine;`);
  return make(S, tf, fmtB);
}

test('the free line is the default library\'s free room, in "{free} free" words', () => {
  assert.match(freeLineSrc, /tf\('\{free\} free', \{ free: fmtB\(lib\.free\) \}\)/);
  const S = { libs: [{ path: '/other', free: 99 }, { path: '/lib', free: 123, default: true }] };
  assert.equal(loadFreeLine(S)(), '123B free');
});

test('no free line when libraries() has not said', () => {
  assert.equal(loadFreeLine({})(), '');
  assert.equal(loadFreeLine({ libs: [] })(), '');
  assert.equal(loadFreeLine({ libs: [{ path: '/lib', free: 123 }] })(), '');
  assert.equal(loadFreeLine({ libs: [{ path: '/lib', free: null, default: true }] })(), '');
});

test('the Storage panel loads the libraries it needs and shows the free line above the sum', () => {
  const settings = spanOf(phone, 'function viewSettings() {', '// Achievements as a tab of its own');
  assert.match(settings, /if \(!S\.libs && typeof loadLibs === 'function'\) loadLibs\(\);/);
  const freeAt = settings.indexOf('const freeTxt = freeLine();');
  const sumAt = settings.indexOf('ph-storh');
  assert.ok(freeAt >= 0 && sumAt > freeAt);
  assert.match(settings, /\$\{freeTxt \? `<div class="ph-mut" style="font-size:12\.5px">\$\{esc\(freeTxt\)\}<\/div>` : ''\}<div class="ph-storh">/);
});

test('a game\'s page shows the free line next to Size, from the same helper', () => {
  const page = spanOf(phone, 'function gameHTML(a) {', '// Where a rectangle sits');
  const sizeAt = page.indexOf("[sizeOf(a), t('Size')]");
  const freeAt = page.indexOf("[freeLine(), t('Storage')]");
  const dlAt = page.indexOf("t('Downloads')");
  assert.ok(sizeAt >= 0 && freeAt > sizeAt && dlAt > freeAt);
});

// ---------- the new sort label, in every language ----------

test('Smallest First is translated in all 22 language files', () => {
  const dir = path.join(__dirname, '..', 'ui', 'i18n');
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.json'));
  assert.equal(files.length, 22);
  for (const f of files) {
    const data = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    assert.ok(data['Smallest First'], `${f} is missing Smallest First`);
  }
});
