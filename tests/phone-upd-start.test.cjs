// The update window at launch (.upd-start, app.css z 90) sits under #phone (z 100) on the phone
// layout, so the new-version offer was invisible there. phone.css lifts it over the phone.
const { test } = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const path = require('path');
const vm = require('node:vm');
const css = fs.readFileSync(path.join(__dirname, '..', 'ui', 'phone.css'), 'utf8');
const appCss = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.css'), 'utf8');
const zOf = (src, re) => Number(src.match(re)[1]);

test('on the phone the update window is over #phone', () => {
  const upd = zOf(css, /body\.phone-on \.upd-start\{[^}]*z-index:(\d+)/);
  const phone = zOf(css, /#phone\{[^}]*z-index:(\d+)/);
  assert.ok(upd > phone, `${upd} should be over ${phone}`);
});

test('the lift is only on the phone layout, so desktop and Big Picture keep z 90', () => {
  assert.match(css, /body\.phone-on \.upd-start\{/);
  assert.doesNotMatch(css, /body\.tv-on \.upd-start\{/);
  assert.match(appCss, /\.upd-start\{position:fixed;inset:0;z-index:90;/);
});

test('the update window fits a small screen', () => {
  assert.match(css, /body\.phone-on \.upd-start\{[^}]*padding:16px/);
  assert.match(css, /body\.phone-on \.upd-win\{max-width:calc\(100vw - 32px\)\}/);
});

test('Later and the auto-update switch are finger-sized on the phone', () => {
  assert.match(css, /body\.phone-on \.uw-bar \.btn\.link\{min-height:48px/);
  assert.match(css, /body\.phone-on \.uw-auto\{min-height:44px\}/);
});

// The Android install gate (phone.js) shows its permission sheet inside #phone, under this
// window. When it refuses, updWinGo must close the window so the sheet is reachable, and the
// gate's resume must put the window back (busy) so the download has somewhere to show.
const appJs = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const topFn = (name) => appJs.match(new RegExp(`^(async )?function ${name}\\([^]*?^}`, 'm'))[0];

function updContext({ allowed }) {
  const bits = {};
  const el = {
    dataset: {}, isConnected: true,
    classList: { _s: new Set(),
      add: (c) => el.classList._s.add(c), remove: (c) => el.classList._s.delete(c), contains: (c) => el.classList._s.has(c) },
    remove: () => { el.isConnected = false; },
    querySelector: (sel) => bits[sel] || (bits[sel] = { textContent: '', style: { removeProperty() {}, setProperty() {} } }),
  };
  const appended = [];
  const c = vm.createContext({
    S: { os: 'android', selfUpdating: false },
    window: { droidInstallGate: async () => allowed },
    document: { body: { classList: { contains: () => false }, appendChild: (n) => { appended.push(n); n.isConnected = true; } }, querySelectorAll: () => [] },
    $: (sel, root) => root.querySelector(sel),
    t: (s) => s, tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]), verName: (v) => v,
    toast: () => {}, fail: () => {}, blocked: () => false, cantReplace: () => false, lookForLauncher: () => {},
    invoke: async () => 'downloading',
  });
  vm.runInContext(topFn('updWinReset') + '\n' + topFn('updWinStart') + '\n' + topFn('selfUpdate') + '\n' + topFn('updWinGo'), c);
  return { c, el, appended };
}

test('when the install gate refuses, the update window closes so its sheet can be used', async () => {
  const { c, el } = updContext({ allowed: false });
  let closed = 0;
  await c.updWinGo(el, { version: '1.2.3' }, () => { closed++; el.remove(); });
  assert.equal(closed, 1);
  assert.equal(el.dataset.gated, '1');
  assert.equal(el.classList.contains('busy'), false);
});

test('the gate resume puts the update window back, busy, to download into', async () => {
  const { c, el, appended } = updContext({ allowed: false });
  await c.updWinGo(el, { version: '1.2.3' }, () => el.remove());
  c.window.droidInstallGate = async () => true;
  const started = await c.selfUpdate(el);
  assert.equal(started, false);
  assert.equal(el.dataset.gated, undefined);
  assert.equal(el.isConnected, true);
  assert.deepEqual(appended, [el]);
  assert.equal(el.classList.contains('busy'), true);
  assert.equal(el.dataset.version, '1.2.3');
});

test('without a gate refusal the window stays busy while the download runs', async () => {
  const { c, el } = updContext({ allowed: true });
  let closed = 0;
  await c.updWinGo(el, { version: '1.2.3' }, () => closed++);
  assert.equal(closed, 0);
  assert.equal(el.classList.contains('busy'), true);
});
