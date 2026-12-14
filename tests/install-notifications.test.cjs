const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '../ui/app.js'), 'utf8');
const topFn = (name) => app.match(new RegExp(`^function ${name}\\([^]*?^}`, 'm'))[0];

// An install ending, with the real helpers: which ends count, how they group, and the flush
// that asks the core for a notification (stand-in for the core, recording what it was asked).
function endContext(notifyOn = true) {
  const shown = [];
  let timerCb = null;
  const c = vm.createContext({
    S: { settings: { notify: notifyOn } },
    tf: (s, values) => s.replace(/\{(\w+)\}/g, (_, k) => values[k]),
    tn: (n, one, many) => (n === 1 ? one : many.replace('{n}', n)),
    setTimeout: (cb) => { timerCb = cb; return 1; },
    clearTimeout: () => { timerCb = null; },
    invoke: (cmd, args) => { shown.push([cmd, args]); return Promise.resolve(); },
  });
  const topConst = (name) => app.match(new RegExp(`^const ${name} = .*$`, 'm'))[0];
  vm.runInContext('let endNotifItems = []; let endNotifTimer = null;' + topConst('END_NOTIF_MS') + topFn('endNotifItem') + topFn('endNotifPlan') + topFn('noteEndNotif') + topFn('flushEndNotif'), c);
  c.fireTimer = () => { const cb = timerCb; timerCb = null; if (cb) cb(); };
  c.shown = shown;
  return c;
}

test('one finished install notifies with its name', () => {
  const c = endContext();
  c.noteEndNotif(c.endNotifItem({ phase: 'done' }, 'Lost Odyssey'));
  c.flushEndNotif();
  assert.deepEqual(JSON.parse(JSON.stringify(c.shown)), [['show_notification', { title: 'Lost Odyssey is ready to play.', body: '' }]]);
});

test('three installs finishing inside the window are one summary notification', () => {
  const c = endContext();
  for (const name of ['Alpha', 'Beta', 'Gamma']) c.noteEndNotif(c.endNotifItem({ phase: 'done' }, name));
  c.fireTimer();
  assert.deepEqual(JSON.parse(JSON.stringify(c.shown)), [['show_notification', { title: '3 installs finished', body: 'Alpha, Beta, Gamma' }]]);
});

test('a failed install notifies with the short reason it ended with', () => {
  const c = endContext();
  c.noteEndNotif(c.endNotifItem({ phase: 'error', msg: 'The drive ran out of space.' }, 'Mine'));
  c.flushEndNotif();
  assert.deepEqual(JSON.parse(JSON.stringify(c.shown)), [['show_notification', { title: "Mine didn't finish", body: 'The drive ran out of space.' }]]);
});

test('a cancelled install does not notify', () => {
  const c = endContext();
  assert.equal(c.endNotifItem({ phase: 'cancelled' }, 'Mine'), null);
  // A cancelled source install ends as an error saying "Cancelled" (lib.rs install_source).
  assert.equal(c.endNotifItem({ phase: 'error', msg: 'Cancelled' }, 'Mine'), null);
  c.noteEndNotif(c.endNotifItem({ phase: 'cancelled' }, 'Mine'));
  c.flushEndNotif();
  assert.deepEqual(JSON.parse(JSON.stringify(c.shown)), []);
});

test('with the Notifications setting off, nothing is shown', () => {
  const c = endContext(false);
  c.noteEndNotif(c.endNotifItem({ phase: 'done' }, 'Mine'));
  c.flushEndNotif();
  assert.deepEqual(JSON.parse(JSON.stringify(c.shown)), []);
  assert.deepEqual(JSON.parse(JSON.stringify(c.endNotifPlan([{ name: 'Mine', ok: true }], false))), []);
});

test('an ending with no clear name, or a build pick, does not notify', () => {
  const c = endContext();
  assert.equal(c.endNotifItem({ phase: 'done' }, ''), null);
  assert.equal(c.endNotifItem({ phase: 'error', msg: 'PICK_BUILD|*a.zip\tBuild' }, 'Mine'), null);
  c.flushEndNotif();
  assert.deepEqual(JSON.parse(JSON.stringify(c.shown)), []);
});
