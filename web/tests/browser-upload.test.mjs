import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import test from 'node:test';

function uploadPaths(workflow, artifact) {
  const yaml = readFileSync(
    new URL('../../.github/workflows/' + workflow, import.meta.url),
    'utf8',
  );
  const step = yaml
    .split(/^      - name:/m)
    .find((part) => part.includes('          name: ' + artifact + '\n'));
  assert.ok(step, artifact);
  const paths = step.match(/          path: (.*)\n((?:            \S.*\n)*)/);
  return (paths[1] === '|' ? paths[2].trim().split(/\s*\n\s*/) : [paths[1]]).map((entry) =>
    entry.replace('${{ runner.temp }}/', ''),
  );
}

const ci = [
  ['auth-lifecycle', 'auth-lifecycle-firefox'],
  ['passkey', 'passkey'],
  ['passkey-management', 'passkey-management'],
  ['homepage-layout', 'homepage-layout'],
  ['frontend-resilience', 'frontend-resilience'],
  ['presentation-quality', 'presentation-chromium'],
  ['product-continuity', 'account-tabs-chromium'],
  ['product-continuity', 'room-controls-firefox'],
  ['product-continuity', 'chat-retry'],
  ['media-continuity', 'media-continuity-chromium'],
  ['call-outcomes', 'call-outcomes'],
  ['ui-stress', 'ui-stress'],
  ['accessibility-e2e', 'accessibility-e2e'],
  ['community-e2e', 'community-e2e'],
];
const compat = 'browser-compatibility-${{ matrix.browser }}-${{ matrix.os }}';

test('browser uploads select reviewed files even when a failed attempt produces diagnostic context', () => {
  for (const [workflow, artifact, root] of [
    ...ci.map(([name, root]) => ['ci.yml', name, root]),
    ['browser-compatibility.yml', compat, 'browser-compatibility'],
    ['browser-compatibility.yml', compat, 'browser-compatibility/presentation'],
  ]) {
    const globs = uploadPaths(workflow, artifact);
    // Upload-artifact recursively includes descendants of a matched directory.
    const uploads = (filename) => {
      let entry = root + '/' + filename;
      while (entry !== '.') {
        if (globs.some((glob) => path.matchesGlob(entry, glob))) return true;
        entry = path.dirname(entry);
      }
      return false;
    };
    for (const evidence of [
      'runner-results.json',
      'runner-results.html',
      'step-trace.json',
      'test-results/attempt/browser-lifecycle.json',
    ]) {
      assert.ok(uploads(evidence), root + '/' + evidence);
    }
    for (const privateFile of [
      'test-results/attempt/error-context.md',
      'test-results/attempt/attachments/page.html',
      'test-results/attempt/suite/failure.png',
      'test-results/attempt/suite/unreviewed.json',
      'other-run/runner-results.json',
    ]) {
      assert.equal(uploads(privateFile), false, root + '/' + privateFile);
    }
  }
});
