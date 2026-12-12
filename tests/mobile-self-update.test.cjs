// The launcher's own update on the phone: the sheet's main button downloads in the app (with its
// progress in the button, behind the install gate) instead of opening the browser; the manual
// download stays as a small secondary way out. Runs the real phone.js functions in a vm.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');
const phone = read('phone.js');
const span = (src, a, b) => {
  const s = src.indexOf(a), e = src.indexOf(b, s);
  assert.ok(s >= 0 && e > s, `${a} … ${b}`);
  return src.slice(s, e);
};
const tick = () => new Promise((r) => setTimeout(r, 0));

function updCtx() {
  const calls = { invoke: [], toasts: [], failed: [], sheet: null, gateResumes: [], listened: null, unlistened: false };
  let gateOk = true;
  let updateImpl = async () => null;
  const c = vm.createContext({
    t: (s) => s,
    tf: (s, v) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]),
    esc: String,
    ic: () => '<ic>',
    md: () => '',
    buzz: () => {},
    toast: (msg, err) => calls.toasts.push([msg, !!err]),
    fail: (e) => calls.failed.push(String(e && e.message ? e.message : e)),
    sheet: (html) => { calls.sheet = html; },
    el: { sheet: { querySelector: () => null } },
    T: {
      event: {
        listen: async (ev, cb) => {
          calls.listened = [ev, cb];
          return () => { calls.unlistened = true; };
        },
      },
    },
    invoke: async (cmd, args) => {
      calls.invoke.push([cmd, args]);
      if (cmd === 'update_launcher') return updateImpl();
      return { version: '1.0.5', url: 'https://github.com/o/r/RecompDeck-1.0.5.apk', notes: '' };
    },
  });
  c.window = c;
  c.window.droidInstallGate = async (resume) => {
    if (!gateOk) { calls.gateResumes.push(resume); return false; }
    return true;
  };
  vm.runInContext(span(phone, '  let updBusy = false;', '  // Bring Your Own Recomps.'), c);
  vm.runInContext(span(phone, '  async function act(b) {', '  // A switch flips at once'), c);
  const btn = () => {
    const lbl = { textContent: 'Update' };
    return { disabled: false, textContent: 'Update', dataset: { act: 'self-upd-go' }, querySelector: () => lbl, lbl };
  };
  return { c, calls, btn, setGateOk: (v) => { gateOk = v; }, setUpdateImpl: (f) => { updateImpl = f; } };
}

test('the phone update sheet downloads in the app, with the browser link only as a manual fallback', async () => {
  const { c, calls } = updCtx();
  await c.selfUpd();
  assert.match(calls.sheet, /data-act="self-upd-go"/);
  assert.match(calls.sheet, /<span data-l>Update<\/span>/);
  assert.match(calls.sheet, /It downloads here, then Android asks you to install it\. Your games and settings stay\./);
  assert.doesNotMatch(calls.sheet, /in your browser/);
  // The manual way out stays, small and secondary, pointing at the same file.
  assert.match(calls.sheet, /class="ph-btn sec wide ph-press" data-close="1" data-act="url" data-url="https:\/\/github\.com\/o\/r\/RecompDeck-1\.0\.5\.apk"/);
  assert.match(calls.sheet, /Download manually/);
  assert.equal((calls.sheet.match(/data-act="url"/g) || []).length, 1);
});

test('tapping Update calls update_launcher, ticks the button, listens for self-update and unlistens after', async () => {
  const { c, calls, btn, setUpdateImpl } = updCtx();
  let release;
  setUpdateImpl(() => new Promise((r) => { release = r; }));
  const b = btn();
  const done = c.selfUpdGo(b);
  await tick();
  assert.deepEqual(calls.invoke.map(([cmd]) => cmd), ['update_launcher']);
  assert.equal(b.disabled, true);
  assert.equal(calls.listened[0], 'self-update');
  calls.listened[1]({ payload: { done: 1, total: 4 } });
  assert.equal(b.lbl.textContent, '25%');
  calls.listened[1]({ payload: { done: 4, total: 4, installing: true } });
  assert.equal(b.lbl.textContent, 'Installing…');
  release(null);
  await done;
  assert.equal(calls.unlistened, true);
  // Android is replacing the app: the button stays disabled on Installing.
  assert.equal(b.disabled, true);
  assert.equal(b.lbl.textContent, 'Installing…');
  assert.deepEqual(calls.failed, []);
});

test('without the install permission the gate holds the update, and it resumes once allowed', async () => {
  const { c, calls, btn, setGateOk } = updCtx();
  setGateOk(false);
  const b = btn();
  await c.selfUpdGo(b);
  assert.deepEqual(calls.invoke, []);
  assert.equal(b.disabled, false);
  assert.equal(calls.gateResumes.length, 1);
  setGateOk(true);
  await calls.gateResumes[0]();
  assert.deepEqual(calls.invoke.map(([cmd]) => cmd), ['update_launcher']);
});

test('a failed update reports the core message and gives the button back', async () => {
  const { c, calls, btn, setUpdateImpl } = updCtx();
  setUpdateImpl(async () => { throw new Error("The new version didn't download right (its checksum doesn't match). Try again."); });
  const b = btn();
  await c.selfUpdGo(b);
  assert.deepEqual(calls.failed, ["The new version didn't download right (its checksum doesn't match). Try again."]);
  assert.deepEqual(calls.toasts, []);
  assert.equal(b.disabled, false);
  assert.equal(b.lbl.textContent, 'Update');
  assert.equal(calls.unlistened, true);
});

test('cancelling Android\'s installer is a quiet Cancelled, not an error', async () => {
  const { c, calls, btn, setUpdateImpl } = updCtx();
  setUpdateImpl(async () => { throw 'Cancelled'; });
  const b = btn();
  await c.selfUpdGo(b);
  assert.deepEqual(calls.toasts, [['Cancelled.', false]]);
  assert.deepEqual(calls.failed, []);
  assert.equal(b.disabled, false);
});

test('the sheet button is wired through act() to the in-app update', async () => {
  const { c, calls, btn } = updCtx();
  await c.act(btn());
  assert.deepEqual(calls.invoke.map(([cmd]) => cmd), ['update_launcher']);
});
