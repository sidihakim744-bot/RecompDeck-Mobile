const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const read = (f) => fs.readFileSync(path.join(__dirname, '../ui', f), 'utf8');
const app = read('app.js'), tv = read('tv.js'), account = read('account.js');

// The three checks out of app.js, run against a launcher state.
function checks(S) {
  const start = app.indexOf('const sponsLocalOff = ');
  const end = app.indexOf('function sponsBand(');
  assert.ok(start >= 0 && end > start);
  const box = { S };
  vm.runInNewContext(app.slice(start, end) + '\nthis.out = JSON.stringify({ local: sponsLocalOff(), account: sponsAccountOff(), off: sponsOff() });', box);
  return JSON.parse(box.out);
}
const signedIn = (sponsored) => ({ signedIn: true, user: sponsored === undefined ? { uid: '1' } : { uid: '1', sponsored } });

test('the account turning it off on the website turns it off here too', () => {
  assert.deepEqual(checks({ settings: { ui: {} }, account: signedIn(false) }), { local: true, account: true, off: true });
});

test('on for the account, or an older answer without it: this fork defaults it off until the player opts in here', () => {
  assert.deepEqual(checks({ settings: { ui: {} }, account: signedIn(true) }), { local: true, account: false, off: true });
  assert.deepEqual(checks({ settings: { ui: {} }, account: signedIn(undefined) }), { local: true, account: false, off: true });
  assert.deepEqual(checks({ settings: { ui: { hide_buy: true } }, account: signedIn(true) }), { local: true, account: false, off: true });
  assert.deepEqual(checks({ settings: { ui: { hide_buy: false } }, account: signedIn(true) }), { local: false, account: false, off: false });
});

test('signed out, the account\'s last answer no longer counts (the fork default still hides it)', () => {
  assert.deepEqual(checks({ settings: { ui: {} }, account: { signedIn: false, user: { sponsored: false } } }), { local: true, account: false, off: true });
  assert.deepEqual(checks({ settings: {}, account: null }), { local: true, account: false, off: true });
  assert.deepEqual(checks({ settings: { ui: { hide_buy: false } }, account: { signedIn: false, user: { sponsored: false } } }), { local: false, account: false, off: false });
});

test('the switch is hidden in Settings and Big Picture while the account has it off', () => {
  assert.match(app, /\+ \(sponsAccountOff\(\) \? '' : group\(t\('Sponsored'\), row\(t\('Show sponsored content'\)/);
  assert.match(tv, /\$\{sponsAccountOff\(\) \? '' : `\$\{head\(t\('Sponsored'\)\)\}\s*<button type="button" class="tv-item" data-f data-key="s:sponsored"/);
  // Big Picture's switch flips the PC's own setting, not what the account says.
  assert.match(tv, /case 'sponsored': sfx\('select'\); await saveUi\(\{ hide_buy: !sponsLocalOff\(\) \}\)/);
});

test('a change on the account redraws at once', () => {
  assert.match(account, /const sponsWas = typeof sponsAccountOff === 'function' && sponsAccountOff\(\);/);
  assert.match(account, /if \(typeof sponsAccountOff === 'function' && sponsAccountOff\(\) !== sponsWas\) render\(true\);/);
});
