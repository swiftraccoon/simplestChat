import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const engine = process.env.CADDY_TEST_ENGINE;
const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');

test('pinned Caddy adapts the maintained privacy filter and leaves site access logs disabled', {
  skip: !engine && 'Set CADDY_TEST_ENGINE to docker or podman with the pinned image available',
}, () => {
  assert.ok(['docker', 'podman'].includes(engine));
  const inventory = read('ops/ansible/group_vars/benchmark_hosts.yml');
  const image = inventory.match(/^scpub_caddy_image: >-\n\s+(\S+@sha256:[a-f0-9]{64})$/m)?.[1];
  assert.ok(image, 'Expected the production proxy image pinned by digest');

  // Adapt and validate the unchanged Caddyfile through stdin, entirely offline.
  const result = spawnSync(engine, [
    'run', '--rm', '--interactive', '--pull=never', '--network=none', '--read-only',
    '--user=10001:10001', '--cap-drop=ALL', '--cap-add=NET_BIND_SERVICE',
    '--security-opt=no-new-privileges', '--env=TRUSTED_PROXY_SECRET=validation-placeholder',
    image, 'caddy', 'adapt', '--config', '-', '--adapter', 'caddyfile', '--validate',
  ], { input: read('Caddyfile'), encoding: 'utf8', timeout: 20_000, maxBuffer: 256 * 1024 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, 'Pinned Caddy could not adapt and validate the maintained configuration');
  const adapted = JSON.parse(result.stdout);

  // Omitting writer uses Caddy's standard error output. The only configured
  // logger must attach the filter directly to that default output.
  assert.deepEqual(adapted.logging, {
    logs: {
      default: {
        encoder: {
          format: 'filter',
          wrap: { format: 'json' },
          fields: { request: { filter: 'delete' }, upstream_request: { filter: 'delete' } },
        },
      },
    },
  });
  const servers = Object.values(adapted.apps.http.servers);
  assert.ok(servers.length > 0);
  for (const server of servers) assert.ok(!Object.hasOwn(server, 'logs'));
});
