// Phone-layout toasts must paint: #toasts lives inside .island, and the phone stylesheet
// used to hide the whole island (`body.phone-on .island{display:none}`), which no
// descendant `position:fixed` can escape — every phone toast (update verdicts, errors,
// "Copied.") rendered invisibly, so pressing Check for updates looked like a no-op.
// The island now dissolves instead (display:contents): #toasts keeps its fixed phone
// styling, and #isl stays hidden on phone-on via paintIsland's el.hidden plus the
// `[hidden]{display:none!important}` reset in app.css.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');

test('phone toasts are not hidden inside a display:none island', () => {
  const css = read('phone.css');
  assert.doesNotMatch(css, /body\.phone-on \.island\{display:none\}/);
  assert.match(css, /body\.phone-on \.island\{display:contents\}/);
  assert.match(css, /body\.phone-on #toasts\{position:fixed/);
});

test('the download pill stays hidden on the phone layout', () => {
  assert.match(read('app.css'), /\[hidden\]\{display:none!important\}/);
  assert.match(read('app.js'), /classList\.contains\('phone-on'\)/);
});
