const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');
const fn = (name) => app.match(new RegExp(`^function ${name}\\([^]*?^}`, 'm'))[0];
// Values handed back from the vm carry its Array/Object prototypes, which deepStrictEqual
// refuses; round-tripping through JSON keeps the comparison about the values.
const plain = (x) => JSON.parse(JSON.stringify(x));
const searchCode = [
  app.match(/^const fold = .*$/m)[0],
  app.match(/^const sfold = .*$/m)[0],
  app.match(/^const sMatch = \(hay, q\) => \{[\s\S]*?\n\};/m)[0],
].join('\n');

function context(extra = {}) {
  return vm.createContext({
    S: { library: {}, settings: { ui: {} }, updates: {}, easy: new Set() },
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]),
    esc: String,
    ...extra,
  });
}

function tagsContext() {
  const c = context();
  vm.runInContext(searchCode + '\n' + ['normGameTags', 'gameTagsOf', 'addGameTag', 'removeGameTag', 'gameTagMatch'].map(fn).join('\n'), c);
  return c;
}

test('your tags are trimmed, capped in length and count, and deduped without case', () => {
  const c = tagsContext();
  assert.deepEqual(plain(c.normGameTags(['  Alpha ', 'alpha', 'BETA', '', '   ', 'x'.repeat(30)])), ['Alpha', 'BETA', 'x'.repeat(24)]);
  const many = Array.from({ length: 15 }, (_, i) => 'tag' + i);
  assert.equal(c.normGameTags(many).length, 12);
  assert.deepEqual(plain(c.normGameTags(null)), []);
  assert.deepEqual(plain(c.normGameTags('nope')), []);
});

test('adding a tag normalizes it, and a tag already there in another case stays once', () => {
  const c = tagsContext();
  assert.deepEqual(plain(c.addGameTag(['One'], '  two ')), ['One', 'two']);
  assert.deepEqual(plain(c.addGameTag(['One'], 'ONE')), ['One']);
  assert.deepEqual(plain(c.addGameTag([], '')), []);
});

test('removing a tag takes it out whatever case it was typed in', () => {
  const c = tagsContext();
  assert.deepEqual(plain(c.removeGameTag(['Cozy', 'Racing'], 'cozy')), ['Racing']);
  assert.deepEqual(plain(c.removeGameTag(['Cozy'], 'missing')), ['Cozy']);
});

test('your tags for a game come from settings.ui.game_tags, normalized', () => {
  const c = tagsContext();
  c.S.settings.ui.game_tags = { g1: ['  Mine ', 'mine', 'Other'], g2: ['Nope'.repeat(10)] };
  assert.deepEqual(plain(c.gameTagsOf('g1')), ['Mine', 'Other']);
  assert.deepEqual(plain(c.gameTagsOf('absent')), []);
});

test('a search word matching one of your tags finds the game', () => {
  const c = tagsContext();
  assert.equal(c.gameTagMatch(['Cozy Game'], 'cozy'), true);
  assert.equal(c.gameTagMatch(['Pokémon-like'], 'pokemon'), true);
  assert.equal(c.gameTagMatch(['Cozy Game'], 'zelda'), false);
  assert.equal(c.gameTagMatch([], 'cozy'), false);
  assert.equal(c.gameTagMatch(['Cozy Game'], ''), false);
});

test('the short play-time formatter says minutes, then hours and minutes', () => {
  const c = context({
    document: { documentElement: { lang: 'en' } },
    fmtNum: (n) => String(n),
    fmtTime: (s) => 'long:' + s,
  });
  vm.runInContext(app.match(/^const fmtTimeShort = \(s\) => \{[\s\S]*?\n\};/m)[0], c);
  vm.runInContext('globalThis.fmtTimeShort = fmtTimeShort;', c);
  assert.equal(c.fmtTimeShort(2700), '45 min');
  assert.equal(c.fmtTimeShort(11520), '3 hrs 12 min');
  assert.equal(c.fmtTimeShort(3600), '1 hr');
  assert.equal(c.fmtTimeShort(0), 'Not yet');
});

test('most played puts the bigger time first and unknown or zero last', () => {
  const c = context();
  vm.runInContext(fn('cmpPlayedSecs') + '\n' + fn('playedSecsFor'), c);
  assert.ok(c.cmpPlayedSecs(100, 50) < 0);
  assert.ok(c.cmpPlayedSecs(50, 100) > 0);
  assert.ok(c.cmpPlayedSecs(0, 10) > 0);
  assert.ok(c.cmpPlayedSecs(10, 0) < 0);
  assert.ok(c.cmpPlayedSecs(undefined, 5) > 0);
  assert.equal(c.cmpPlayedSecs(0, undefined), 0);
  assert.equal(c.cmpPlayedSecs(60, 60), 0);
});

test('the played seconds prefer the core field, then the older fields', () => {
  const c = context();
  vm.runInContext(fn('playedSecsFor'), c);
  assert.equal(c.playedSecsFor({ played_seconds: 100, played_secs: 50 }, { played_secs: 999 }), 100);
  assert.equal(c.playedSecsFor({ played_secs: 50 }, { played_secs: 999 }), 50);
  assert.equal(c.playedSecsFor({}, { played_secs: 999 }), 999);
  assert.equal(c.playedSecsFor({}, null), 0);
  assert.equal(c.playedSecsFor(null, null), 0);
});

function attentionContext(s) {
  const c = context({
    S: s,
    easyNotReady: () => false,
    parentId: (id) => id,
  });
  vm.runInContext(
    app.match(/^const needsSetup = .*$/m)[0] + '\n'
    + app.match(/^const setupDone = .*$/m)[0] + '\n'
    + fn('attentionKind') + '\n' + fn('needsAttention') + '\n' + fn('attentionApps'),
    c);
  return c;
}

const attState = () => ({
  library: { g1: {}, g2: {}, g3: {} },
  settings: { ui: { setup_ok: {} } },
  updates: { g2: 'v2' },
  easy: new Set(),
});

test('a game still needing its setup, not done by you, needs attention', () => {
  const c = attentionContext(attState());
  assert.equal(c.attentionKind({ id: 'g1', setup_required: true }), 'setup');
  assert.equal(c.needsAttention({ id: 'g1', setup_required: true }), true);
});

test('a setup you already said is done no longer needs attention', () => {
  const s = attState();
  s.settings.ui.setup_ok = { g1: true };
  const c = attentionContext(s);
  assert.equal(c.attentionKind({ id: 'g1', setup_required: true }), '');
});

test('an update waiting needs attention, and a healthy game does not', () => {
  const c = attentionContext(attState());
  assert.equal(c.attentionKind({ id: 'g2' }), 'update');
  assert.equal(c.attentionKind({ id: 'g3' }), '');
  assert.equal(c.needsAttention({ id: 'g3' }), false);
  assert.deepEqual(plain(c.attentionApps([{ id: 'g1', setup_required: true }, { id: 'g2' }, { id: 'g3' }]).map((a) => a.id)), ['g1', 'g2']);
});

test('a game that is not installed never needs attention', () => {
  const c = attentionContext(attState());
  assert.equal(c.attentionKind({ id: 'gone', setup_required: true }), '');
  assert.equal(c.attentionKind(null), '');
});

test('the achievements filter matches names the way search does', () => {
  const c = context();
  vm.runInContext(searchCode + '\n' + fn('achItemsFiltered'), c);
  const items = [{ name: 'First Step' }, { name: 'Boss Fight' }, { name: 'Pokémon Master' }];
  assert.deepEqual(plain(c.achItemsFiltered(items, '').map((a) => a.name)), ['First Step', 'Boss Fight', 'Pokémon Master']);
  assert.deepEqual(plain(c.achItemsFiltered(items, 'boss').map((a) => a.name)), ['Boss Fight']);
  assert.deepEqual(plain(c.achItemsFiltered(items, 'pokemon').map((a) => a.name)), ['Pokémon Master']);
  assert.deepEqual(plain(c.achItemsFiltered(items, 'zelda')), []);
  assert.deepEqual(plain(c.achItemsFiltered(null, 'boss')), []);
});

test('copying an image is refused cleanly where ClipboardItem is not there', () => {
  const bare = context({ navigator: {} });
  vm.runInContext(fn('canCopyImage'), bare);
  assert.equal(bare.canCopyImage(), false);

  const noNav = context();
  vm.runInContext(fn('canCopyImage'), noNav);
  assert.equal(noNav.canCopyImage(), false);

  const able = context({ navigator: { clipboard: { write: async () => {} } }, ClipboardItem: function ClipboardItem() {} });
  vm.runInContext(fn('canCopyImage'), able);
  assert.equal(able.canCopyImage(), true);
});

test('new for you keeps catalogue entries in order and drops unknown ids', () => {
  const cat = { a: { id: 'a', name: 'A' }, b: { id: 'b', name: 'B' } };
  const c = context({ byId: (id) => cat[id] || null });
  vm.runInContext(fn('newForYouApps'), c);
  assert.deepEqual(plain(c.newForYouApps(['b', 'gone', 'a', 'b']).map((x) => x.id)), ['b', 'a']);
  assert.deepEqual(plain(c.newForYouApps([])), []);
  assert.deepEqual(plain(c.newForYouApps(null)), []);
  assert.deepEqual(plain(c.newForYouApps(['gone'])), []);
});

test('verify shows twelve missing files at a time and counts the rest', () => {
  const c = context();
  vm.runInContext(fn('verifyShown'), c);
  const many = Array.from({ length: 20 }, (_, i) => 'f' + i);
  const r = plain(c.verifyShown(many));
  assert.equal(r.shown.length, 12);
  assert.equal(r.rest, 8);
  assert.deepEqual(plain(c.verifyShown(['only'])), { shown: ['only'], rest: 0 });
  assert.deepEqual(plain(c.verifyShown(null)), { shown: [], rest: 0 });
});
