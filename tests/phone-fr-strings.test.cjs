// Every text the phone shows, in French: ui/phone.js goes through t()/tf()/tn()/N_() like the
// rest of the launcher, and a text with no entry in fr.json stays English for a French player
// even when the PC launcher already has the French for it.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', f), 'utf8').replace(/\r\n/g, '\n');
const fr = JSON.parse(read('ui/i18n/fr.json'));

// The same literals tools/launcher-i18n.py collects from a JS file: the first string of
// t()/tf()/N_(), and both strings of tn().
const LIT = String.raw`('(?:[^'\\\n]|\\.)*'|"(?:[^"\\\n]|\\.)*")`;
const unquote = (s) => s.slice(1, -1).replace(/\\(.)/g, (m, c) => (c === 'n' ? '\n' : c === 't' ? '\t' : c));

function phoneStrings() {
  const src = read('ui/phone.js');
  const out = new Set();
  for (const m of src.matchAll(new RegExp(String.raw`(?<![\w.$])(?:t|tf|N_)\(\s*` + LIT, 'g'))) out.add(unquote(m[1]));
  for (const m of src.matchAll(new RegExp(String.raw`(?<![\w.$])tn\([^\n]*?,\s*` + LIT + String.raw`\s*,\s*` + LIT + String.raw`\s*\)`, 'g'))) {
    out.add(unquote(m[1]));
    out.add(unquote(m[2]));
  }
  out.delete('');
  return out;
}

test('every text the phone shows is in the French file', () => {
  const strings = phoneStrings();
  assert.ok(strings.size > 500, `extractor saw only ${strings.size} phone texts`);
  const missing = [...strings].filter((s) => !(s in fr)).sort();
  assert.deepEqual(missing, []);
});

// The audit's words, word for word from the PC launcher's fr.json (RecompLauncher): the phone
// reaches Colour and Unknown through the shared Settings and download sheets in app.js, so
// they are pinned here even though phone.js itself never says them.
test('the audit words are the PC French, word for word', () => {
  assert.equal(fr.Download, 'Télécharger');
  assert.equal(fr['Download sources'], 'Sources de téléchargement');
  assert.equal(fr.Colour, 'Couleur');
  assert.equal(fr['Move up'], 'Monter');
  assert.equal(fr['Move down'], 'Descendre');
  assert.equal(fr.Unknown, 'Inconnu');
  assert.equal(fr['That game has no download left.'], "Ce jeu n'a plus aucun téléchargement disponible.");
});
