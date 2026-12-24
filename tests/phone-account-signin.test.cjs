// Android's catalogue follows the account when it can: signing out refreshes it, and a sign-in
// refreshes it again when the core kept a tester-gate reason. The account code is run here with
// mocked account answers, so the transition itself decides whether the catalogue is asked for.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const account = fs.readFileSync(path.join(__dirname, '..', 'ui/account.js'), 'utf8');
const start = account.indexOf('async function loadAccount(');
const end = account.indexOf('// ---------- your reports ----------', start);
assert.ok(start >= 0 && end > start);
const loadAccountSource = account.slice(start, end);

function loader(S, states) {
  let at = 0;
  const catalogCalls = [];
  const invoke = async (cmd) => {
    if (cmd !== 'account_state') return {};
    const answer = states[at++];
    return answer || { signedIn: false };
  };
  const loadCatalog = async (force) => { catalogCalls.push(force); };
  const make = new Function('S', 'invoke', 'loadCatalog', 'renderAccountBits', 'forgetSaveStatus',
    'loadMyCard', 'loadMyReports', 'libSync', 'playSync', 'sponsSync', 'askCloudAll',
    'sponsAccountOff', 'render', 'androidRedraw',
    `${loadAccountSource}\nreturn loadAccount;`);
  const loadAccount = make(S, invoke, loadCatalog, () => {}, () => {}, () => {}, () => {},
    () => {}, async () => false, () => {}, () => {}, () => false, () => {}, () => {});
  return { loadAccount, catalogCalls };
}

// loadAccount only runs while the core says there is a server (account.js reads S.server):
// RecompDeck runs none of its own yet. These test the session-change refreshes, so the fixture
// has a server; the hidden state without one is in no-server-surfaces.test.cjs.
const androidState = (over = {}) => Object.assign({
  os: 'android',
  server: true,
  account: { signedIn: false },
  cat: { apps: [], origins: [] },
  settings: { ui: {} },
  saves: {},
}, over);

test('signing out on Android asks for the catalogue again', async () => {
  const S = androidState({ account: { signedIn: true } });
  const { loadAccount, catalogCalls } = loader(S, [{ signedIn: false }]);
  await loadAccount(false);
  assert.deepEqual(catalogCalls, [true]);
});

test('a mocked sign-out then sign-in refreshes a gated Android catalogue', async () => {
  const S = androidState({ account: { signedIn: true }, listGate: 'Android games are only open to testers' });
  const { loadAccount, catalogCalls } = loader(S, [{ signedIn: false }, { signedIn: true }]);
  await loadAccount(false);
  await loadAccount(true);
  assert.deepEqual(catalogCalls, [true, true]);
});

test('signing in without a gate leaves the Android catalogue alone', async () => {
  const S = androidState();
  const { loadAccount, catalogCalls } = loader(S, [{ signedIn: true }]);
  await loadAccount(true);
  assert.deepEqual(catalogCalls, []);
});
