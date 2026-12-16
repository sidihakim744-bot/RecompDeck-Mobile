// The mobile launcher keeps a way into the community even when the catalogue has not arrived:
// without a site answer it uses the same Discord invite as the PC launcher.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui/app.js'), 'utf8');
const start = app.indexOf('const discordUrl =');
const end = app.indexOf('\n', start);
assert.ok(start >= 0 && end > start);
const make = new Function('S', `${app.slice(start, end)}\nreturn discordUrl;`);

test('Discord falls back to the PC invite without a catalogue answer', () => {
  const discordUrl = make({});
  assert.equal(discordUrl(), 'https://discord.gg/FUzqGM2cvf');
});

test('Discord keeps a valid invite from the catalogue', () => {
  const discordUrl = make({ cat: { site: { discord: 'https://discord.gg/new-invite' } } });
  assert.equal(discordUrl(), 'https://discord.gg/new-invite');
});
