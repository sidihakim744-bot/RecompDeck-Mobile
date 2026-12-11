const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const read = (f) => fs.readFileSync(path.join(__dirname, '../ui', f), 'utf8');
const app = read('app.js'), phone = read('phone.js'), tv = read('tv.js');

// This fork is separate from upstream RecompLauncher: the About screens (the desktop modal and
// Settings → About, the phone's Settings About panel and its Big Picture twin) no longer carry
// upstream support, site or Discord links. They link this fork's own repository instead, with
// the GPL credit as plain text (see mobile-about-settings.test.cjs, which renders them).
// Big Picture on a PC (tv.js) is unchanged and still uses SUPPORT, so the address stays defined.
test('no upstream support, site or Discord button remains on an About screen of app.js or phone.js', () => {
  assert.doesNotMatch(app, /data-x="(support|discord|site)"/);
  assert.doesNotMatch(app, /data-act="url" data-url="\$\{SUPPORT\}"/);
  assert.doesNotMatch(app, /data-act="url" data-url="\$\{esc\(discordUrl\(\)\)\}"/);
  assert.doesNotMatch(phone, /data-act="(discord|support|site)"/);
  assert.doesNotMatch(phone, /case '(discord|site|support)':/);
  // Big Picture's About lost its upstream support row and QR codes too: no SUPPORT address remains.
  assert.doesNotMatch(app, /const SUPPORT = /);
  assert.doesNotMatch(tv, /case 'support':/);
  assert.doesNotMatch(tv, /qr-(support|discord|site)\.svg/);
});

test('no button names or links Ko-fi itself any more', () => {
  for (const [name, src] of [['app.js', app], ['phone.js', phone], ['tv.js', tv]]) {
    assert.doesNotMatch(src, /ko-?fi/i, name);
  }
  for (const f of fs.readdirSync(path.join(__dirname, '../ui/i18n'))) {
    const words = JSON.parse(read('i18n/' + f));
    assert.ok(!Object.keys(words).some((k) => /ko-?fi/i.test(k)), f);
    assert.ok(words['Help keep it running and growing'], f + ' has the new line');
  }
});

test('no upstream QR codes remain in the UI assets', () => {
  for (const f of ['qr-support.svg', 'qr-discord.svg', 'qr-site.svg']) {
    assert.equal(fs.existsSync(path.join(__dirname, '../ui/img', f)), false, f);
  }
});
