// No account sign-in is offered to a player who isn't signed in (there is no site behind the
// launcher): the sidebar button, Settings, first run, Achievements, Reviews and the TV/phone
// entries are absent signed out, and unchanged for a session that already exists.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');
const account = read('account.js'), firstrun = read('firstrun.js'), more = read('more.js');
const achievements = read('achievements.js'), tv = read('tv.js'), phone = read('phone.js');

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
const plain = `
  const N_ = (x) => x, t = (x) => x, esc = (x) => String(x), tf = (x, o) => x.replace(/\\{(\\w+)\\}/g, (m, k) => o[k]);
  const fmtB = () => '', fmtNum = (n) => String(n), CLOUD_ICON = '', SITE = 'https://recomplauncher.com';
  const myCard = () => null, pfSettings = () => '', deviceNameRow = () => '', avatar = () => 'FACE', pfAvatar = () => 'FACE';
`;

// ---------- Settings > Account ----------
function accountSection(S) {
  return new Function('S', 'window', `${plain}
    ${block(account, 'function accountSection(')}
    return accountSection;`)(S, {});
}
const group = (title, body) => `${title} ${body}`;
const row = (title, sub) => `${title} ${sub || ''}`;

test('signed out, Settings > Account offers no sign-in', () => {
  const html = accountSection({ account: { signedIn: false }, settings: { ui: {} } })(group, row);
  assert.doesNotMatch(html, /acc-signin/);
  assert.match(html, /Save backups/);
});

test('signed in, Settings > Account still shows the account and signing out', () => {
  const S = { account: { signedIn: true, user: { username: 'sam' }, used: 0, quota: 10 }, settings: { ui: {} } };
  const html = accountSection(S)(group, row);
  assert.match(html, /acc-signout/);
  assert.doesNotMatch(html, /acc-signin/);
});

// ---------- the sidebar button ----------
function accountBits(S) {
  const b = { hidden: false, innerHTML: '', title: '', classList: { toggle() {} } };
  const fn = new Function('S', '$', 'window', `${plain}
    const reportsUnread = () => false;
    ${block(account, 'function renderAccountBits(')}
    return renderAccountBits;`)(S, () => b, {});
  fn();
  return b;
}

test('signed out, the sidebar account button is hidden', () => {
  const b = accountBits({ account: { signedIn: false }, view: 'home' });
  assert.equal(b.hidden, true);
});

test('signed in, the sidebar account button shows the player', () => {
  // The button needs the server too (account.js renderAccountBits reads S.server): RecompDeck runs
  // none of its own yet, so this is the session that exists once a fork server does. The hidden
  // state without one is in no-server-surfaces.test.cjs.
  const b = accountBits({ server: true, account: { signedIn: true, user: { username: 'sam' } }, view: 'home' });
  assert.equal(b.hidden, false);
  assert.match(b.innerHTML, /sam/);
});

// ---------- first run ----------
function firstSteps(S) {
  const stepsLine = firstrun.match(/^  const steps = .*$/m)[0];
  const stepsArray = firstrun.match(/^  const STEPS = .*$/m)[0];
  return new Function('S', `${stepsArray}\n${stepsLine}\nreturn steps;`)(S);
}

test('signed out, first run has no account or cloud step and goes data to done', () => {
  // The data step (the sharing rows) needs the server too (firstrun.js steps reads S.server);
  // RecompDeck runs none of its own yet. Without one the step is left out as well, which
  // no-server-surfaces.test.cjs checks.
  const steps = firstSteps({ server: true, account: { signedIn: false } })();
  assert.doesNotMatch(steps.join(','), /account|cloud/);
  assert.equal(steps[steps.indexOf('data') + 1], 'done');
});

test('signed in, first run keeps the account step before cloud', () => {
  const steps = firstSteps({ server: true, account: { signedIn: true } })();
  assert.equal(steps[steps.indexOf('account') + 1], 'cloud');
});

// ---------- reviews ----------
test('signed out, asking for a review shows no sign-in button', async () => {
  let shown = null;
  const fn = new Function('window', 'tvOn', 'modal', `${plain}
    ${more.match(/^const SIGNIN_TEXT = .*$/m)[0]}
    ${block(more, 'async function signInToReport(')}
    return signInToReport;`)({}, () => false, (html) => { shown = html; });
  await fn();
  assert.match(shown, /Not Now/);
  assert.doesNotMatch(shown, /data-x="in"/);
});

// ---------- Achievements ----------
function alphaPage(S, A) {
  return new Function('S', 'A', `${plain}
    const WEB = '', STARP = '', PERSON = '', CLOCK = '';
    const head = () => '', noteCard = () => '', webBtn = () => '', cov = () => '', nameOf = (g) => (g && g.name) || '';
    const discordUrl = () => '', date = () => '', applyForm = () => '', fmtN = (n) => String(n);
    ${block(achievements, 'function pageAlpha(')}
    return pageAlpha;`)(S, A);
}

test('signed out, Achievements shows no sign-in button', () => {
  const html = alphaPage({ account: { signedIn: false } }, { status: {}, list: [] })();
  assert.doesNotMatch(html, /<button[^>]*acc-btn/);
  assert.doesNotMatch(html, /<button[^>]*>\s*Sign In/);
  assert.match(html, /Learn More/);
});

test('signed in without a username, Achievements still offers the account page', () => {
  const html = alphaPage({ account: { signedIn: true } }, { status: { needs_name: true }, list: [] })();
  assert.match(html, /Go to Your Account/);
});

// ---------- TV and phone gates ----------
// On the PC the Android gate box stayed but lost its Sign In button; in this fork the gate is
// gone entirely (catalog.rs answers with the public list instead, app.js/phone.js/tv.js keep
// no listGate), so there is no gate box to offer one from at all.
test('the TV Android gate is gone, so no sign-in is offered', () => {
  assert.equal(tv.indexOf('function tvGateBox('), -1);
  assert.equal(tv.indexOf('listGate'), -1);
  assert.doesNotMatch(tv, /data-tvact="signin"[^>]*>\s*<span>\s*Sign in/);
});

test('the phone Android gate is gone, so no sign-in is offered', () => {
  assert.equal(phone.indexOf('function gate('), -1);
  assert.equal(phone.indexOf('listGate'), -1);
  assert.doesNotMatch(phone, /data-act="signin"/);
});

test('the phone first-time setup has no account step', () => {
  // The full list is FTS_ALL; the share step is left out while RecompDeck runs no server (phone.js
  // ftsSteps reads S.server), which no-server-surfaces.test.cjs checks.
  const steps = phone.match(/const FTS_ALL = \[([^\]]+)\]/)[1];
  assert.doesNotMatch(steps, /account/);
  assert.match(steps, /'share', 'done'/);
});
