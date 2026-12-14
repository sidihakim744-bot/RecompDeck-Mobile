// Opening the launcher from a browser link or a share: the manifest offers the app for
// recompdeck:// links (VIEW, BROWSABLE) and for shared text (SEND, text/plain), and the
// launcher's own MAIN/LAUNCHER door stays as it was.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const manifest = fs.readFileSync(path.join(__dirname, '..', 'src-tauri/gen/android/app/src/main/AndroidManifest.xml'), 'utf8');
const filters = () => manifest.match(/<intent-filter[\s\S]*?<\/intent-filter>/g) || [];

test('recompdeck:// links open the launcher in a browser', () => {
  const view = filters().find((f) => f.includes('android.intent.action.VIEW'));
  assert.ok(view, 'a VIEW intent-filter');
  assert.match(view, /android\.intent\.category\.BROWSABLE/);
  assert.match(view, /android:scheme="recompdeck"/);
});

test('shared text can be sent to the launcher', () => {
  const send = filters().find((f) => f.includes('android.intent.action.SEND'));
  assert.ok(send, 'a SEND intent-filter');
  assert.match(send, /android:mimeType="text\/plain"/);
});

test('the launcher still opens from the home screen', () => {
  assert.match(manifest, /android\.intent\.action\.MAIN/);
  assert.match(manifest, /android\.intent\.category\.LAUNCHER/);
});

test('the source question is drawn over the phone layout', () => {
  // ask() appends its .scrim to the body; on the phone it must sit above #phone (z-index 100),
  // or the confirmation for a followed source link would hide under the phone pages.
  const css = fs.readFileSync(path.join(__dirname, '..', 'ui/phone.css'), 'utf8');
  const phoneZ = Number(css.match(/#phone\{[^}]*z-index:(\d+)/)[1]);
  const scrimZ = Number(css.match(/body\.phone-on \.scrim\{z-index:(\d+)\}/)[1]);
  assert.ok(scrimZ > phoneZ, `scrim ${scrimZ} over phone ${phoneZ}`);
});
