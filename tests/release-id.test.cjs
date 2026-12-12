const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

// A stand-in for gh: the tag lookup only knows published releases, and the release list answers
// from lists.json, one answer per call (the last one repeats), like a list that catches up late.
function run(tag, { published = {}, lists = [[]], tries = '3' } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'release-id-'));
  fs.writeFileSync(path.join(dir, 'lists.json'), JSON.stringify(lists));
  fs.writeFileSync(path.join(dir, 'published.json'), JSON.stringify(published));
  // The stand-in implements the two gh api forms release-id.sh uses directly, in node, so the
  // test needs no jq: a tag lookup in published.json, and the n-th list answer in lists.json
  // (the calls counter is kept), filtered to the tag the --jq filter names, newest first.
  fs.writeFileSync(path.join(dir, 'gh'), `#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const dir = '${dir}';
const url = process.argv[3] || '';
const filter = process.argv[5] || '';
const read = (name) => JSON.parse(fs.readFileSync(path.join(dir, name), 'utf8'));
const tagPath = '/releases/tags/';
if (url.includes(tagPath)) {
  const tag = url.slice(url.indexOf(tagPath) + tagPath.length);
  const id = read('published.json')[tag];
  if (id != null) console.log(id);
  else { console.log('{"message":"Not Found","status":"404"}'); process.exit(1); }
} else if (url.includes('/releases?per_page=')) {
  const callsPath = path.join(dir, 'calls');
  const n = fs.existsSync(callsPath) ? Number(fs.readFileSync(callsPath, 'utf8')) || 0 : 0;
  fs.writeFileSync(callsPath, String(n + 1));
  const lists = read('lists.json');
  const list = lists[Math.min(n, lists.length - 1)] || [];
  const m = filter.match(/tag_name == "([^"]+)"/);
  const tag = m ? m[1] : '';
  const hits = list.filter((r) => r.tag_name === tag).sort((a, b) => String(a.created_at).localeCompare(String(b.created_at)));
  if (hits.length) console.log(hits[hits.length - 1].id);
} else process.exit(1);
`, { mode: 0o755 });
  const result = spawnSync('bash', [path.join(__dirname, '../tools/release-id.sh'), tag, tries], {
    encoding: 'utf8',
    env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, GITHUB_REPOSITORY: 'o/r', RELEASE_ID_WAIT: '0' },
  });
  result.calls = Number(fs.existsSync(path.join(dir, 'calls')) ? fs.readFileSync(path.join(dir, 'calls'), 'utf8') : 0);
  fs.rmSync(dir, { recursive: true, force: true });
  return result;
}

const draft = (id, created) => ({ id, tag_name: 'v0.95.0-beta.1', draft: true, created_at: created });
const linux = process.platform !== 'linux';

test('a published release is found by its tag, without the list', { skip: linux }, () => {
  const r = run('v0.90.0-beta.70', { published: { 'v0.90.0-beta.70': 461524564 } });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout.trim(), '461524564');
  assert.equal(r.calls, 0);
});

test('a draft the list only shows late is still found', { skip: linux }, () => {
  const r = run('v0.95.0-beta.1', { lists: [[], [], [draft(466629382, '2026-12-02T16:39:35Z')]] });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout.trim(), '466629382');
  assert.equal(r.calls, 3);
});

test('with two drafts for the tag the newest is used', { skip: linux }, () => {
  const r = run('v0.95.0-beta.1', { lists: [[draft(2, '2026-12-02T18:00:00Z'), draft(1, '2026-12-02T16:00:00Z')]] });
  assert.equal(r.stdout.trim(), '2');
});

test('no release prints nothing and fails, after its tries', { skip: linux }, () => {
  const r = run('v9.9.9', { tries: '2' });
  assert.equal(r.status, 1);
  assert.equal(r.stdout, '');
  assert.equal(r.calls, 2);
});
