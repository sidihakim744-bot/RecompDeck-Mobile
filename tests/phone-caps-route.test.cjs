// The phone's start-up routing and its Capabilities screen (mobile parity lane 1): the core's
// phone_state decides wizard or hub in one place, and the manifest from the core renders as-is.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', f), 'utf8');
const phone = read('ui/phone.js');
const body = (name) => phone.match(new RegExp(`function ${name}\\([^)]*\\) \\{[^]*?\\n  \\}\\n`))[0];

const startScreen = new Function(`${body('startScreen')} return startScreen;`)();

test('first launch not finished opens the wizard, finished opens the hub', () => {
  assert.equal(startScreen({ firstRunDone: false }, true, true, false), 'wizard');
  assert.equal(startScreen({ firstRunDone: true }, false, true, false), 'hub');
});

test('without a core answer the settings decide, as before', () => {
  assert.equal(startScreen(null, false, true, false), 'wizard');
  assert.equal(startScreen(null, true, true, false), 'hub');
  assert.equal(startScreen({}, false, true, false), 'wizard');
  assert.equal(startScreen(undefined, true, true, false), 'hub');
});

test('off Android, or already in Big Picture, the hub always wins', () => {
  assert.equal(startScreen({ firstRunDone: false }, false, false, false), 'hub');
  assert.equal(startScreen({ firstRunDone: false }, false, true, true), 'hub');
});

const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;');
const capsHTML = new Function('t', 'esc', 'CAP_WORDS', `${body('capsHTML')} return capsHTML;`)(
  (s) => s, esc, { supported: 'Supported', partial: 'Partial', missing: 'Missing', blocked: 'Blocked' });

const MOCK = [
  { id: 'cover_badges', labelKey: 'Cover Badges', status: 'missing', note: 'No badges yet.' },
  { id: 'big_picture', labelKey: 'Big Picture Phone Mode', status: 'supported' },
  { id: 'downloads', labelKey: 'Downloads and Queue', status: 'partial', note: 'Queue yes, pause no.' },
];

test('the Capabilities screen renders the manifest as it was given', () => {
  const html = capsHTML(MOCK);
  assert.match(html, /<b>Cover Badges<\/b><span>No badges yet\.<\/span>/);
  assert.match(html, /ph-capst st-missing">Missing</);
  assert.match(html, /ph-capst st-supported">Supported</);
  assert.match(html, /ph-capst st-partial">Partial</);
  // No note in the answer: no empty note line, and no "undefined" text either.
  assert.match(html, /<b>Big Picture Phone Mode<\/b><\/div>/);
  assert.doesNotMatch(html, /undefined/);
});

test('an unknown status word falls back to Missing, and escapes are kept', () => {
  const html = capsHTML([{ id: 'x', labelKey: '<b>Hi</b>', status: 'weird' }]);
  assert.match(html, /&lt;b>Hi&lt;\/b>/);
  assert.match(html, /ph-capst st-weird">Missing</);
});

test('still loading and nothing answered each say so, in their own words', () => {
  assert.match(capsHTML(null), /Loading…/);
  assert.match(capsHTML(undefined), /Loading…/);
  assert.match(capsHTML([]), /Capabilities unavailable right now\./);
});

test('the manifest in Rust and the words registered in phone.js stay in step', () => {
  const rust = read('src-tauri/src/phone_native.rs');
  const labels = [...rust.matchAll(/label_key: "([^"]+)"/g)].map((m) => m[1]);
  const notes = [...rust.matchAll(/note: Some\("([^"]+)"\)/g)].map((m) => m[1]);
  assert.ok(labels.length >= 10, 'manifest labels read from Rust');
  assert.equal(notes.length, labels.length - 1, 'every capability but one carries a note');
  // JS literals escape the apostrophe; the Rust text does not.
  const registered = phone.replace(/\\'/g, "'");
  for (const text of [...labels, ...notes]) assert.ok(registered.includes(`N_('${text}')`), `not registered: ${text}`);
  for (const status of ['supported', 'partial', 'missing', 'blocked']) assert.match(phone, new RegExp(`N_\\('${status[0].toUpperCase()}${status.slice(1)}'\\)`));
});

test('the wiring: boot routes through phone_state, Settings opens the caps page', () => {
  assert.match(phone, /invoke\('phone_state'\)/);
  assert.match(phone, /invoke\('phone_capabilities'\)/);
  assert.match(phone, /routeStart\(\);\n/);
  assert.match(phone, /data-sub="caps"/);
  assert.match(phone, /s\.t === 'caps'/);
  assert.match(phone, /d\.sub === 'caps'\) capsWant\(\)/);
});
