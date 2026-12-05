import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

// Offline source invariants, not a replacement for `caddy validate` against the
// deployment's exact image and environment. Never start a proxy or contact a CA.
const source = readFileSync(new URL('../../Caddyfile', import.meta.url), 'utf8');
const configuration = source.split('\n').filter(line => !/^\s*#/.test(line)).join('\n');

test('Caddy supports deployment environment overrides while retaining host-local defaults', () => {
  assert.match(configuration, /^\{\$CADDY_DOMAIN:simplestchat\.example\.com\} \{$/m);
  assert.match(configuration, /^\s*reverse_proxy \{\$CADDY_UPSTREAM:127\.0\.0\.1:3000\} \{$/m);
  assert.equal((configuration.match(/^\s*reverse_proxy\b/gm) ?? []).length, 1);
});

test('Caddy denies the root and descendant paths of private operational endpoints', () => {
  const matcher = configuration.match(/^\s*@private path (.+)$/m);
  assert.ok(matcher, 'The shared private-endpoint matcher must be explicit');
  assert.deepEqual(matcher[1].split(/\s+/).sort(),
    ['/metrics', '/metrics/*', '/diagnostics', '/diagnostics/*'].sort());
  assert.match(configuration, /^\s*respond @private "Not Found" 404$/m);
  assert.ok(configuration.indexOf('respond @private') < configuration.indexOf('reverse_proxy'),
    'Private endpoints are denied before the upstream can return a static fallback');
  assert.doesNotMatch(configuration, /^\s*(?:order|rewrite|uri|route|handle_path)\b/m);
});

test('retained public bytes can answer only exact GET or HEAD asset misses', () => {
  assert.match(configuration, /@missing status 404\s+handle_response @missing/);
  assert.match(configuration, /handle @retained_asset \{\s+root \* \/run\/simplestchat-browser-assets\/public/);
  assert.match(configuration, /handle @retained_version \{[\s\S]*?header Cache-Control "no-store"/);
  assert.match(configuration, /handle \{\s+copy_response\s+\}/);
  assert.equal((configuration.match(/^\s*file_server$/gm) ?? []).length, 2);
  const match = configuration.match(/@retained_asset \{\s+method GET HEAD\s+path_regexp retained (.+)/);
  assert.ok(match);
  const allowed = new RegExp(match[1]);
  for (const name of ['/assets/media-abc12345.js', '/assets/index-ab_CD123.css']) assert.match(name, allowed);
  for (const name of ['/api/auth/profile', '/metrics', '/assets/../index.html', '/assets/nested/media-abc12345.js', '/assets/source-abc12345.js.map', '/assets/plain.js']) assert.doesNotMatch(name, allowed);
  assert.match(configuration, /@retained_asset \{[\s\S]*?file \{\s+root \/run\/simplestchat-browser-assets\/public\s+try_files \{path\}/);
  assert.match(configuration, /@retained_version \{\s+method GET HEAD\s+path \/app-version\.json\s+file/);
});

test('Caddy replaces untrusted proxy-authentication headers with the configured secret', () => {
  const headers = configuration.match(/^\s*header_up\b.*$/gm) ?? [];
  assert.deepEqual(headers.map(line => line.trim()),
    ['header_up X-SimplestChat-Proxy {$TRUSTED_PROXY_SECRET}']);
});

test('Caddy keeps HTML fresh without overriding asset or API cache policies', () => {
  assert.match(configuration, /header Cache-Control "no-cache, no-store, must-revalidate" \{\s+match header Content-Type text\/html\*\s+\}/);
  assert.match(configuration, /header Cache-Control "public, max-age=60, immutable"/);
});

test('Caddy leaves admin access at its loopback-only default without remote proxy trust', () => {
  assert.doesNotMatch(configuration, /^\s*admin\b/m);
  assert.doesNotMatch(configuration, /^\s*(?:trusted_proxies|client_ip_headers)\b/m);
});

test('Caddy filters default operational logs and leaves access and verbose logs disabled', () => {
  const [globals, site] = configuration.split(/^\{\$CADDY_DOMAIN:/m);
  const filters = [...globals.matchAll(/^\s*log default \{\s+format filter \{\s+wrap json\s+fields \{\s+request delete\s+upstream_request delete\s+\}\s+\}\s+\}/gm)];
  assert.equal(filters.length, 1);
  const otherDirectives = globals.replace(filters[0][0], '') + site;
  assert.doesNotMatch(otherDirectives, /^\s*(?:log|log_append|log_credentials|debug|trace)\b/m);
});

test('Caddy retains browser isolation, transport security, and media permissions', () => {
  for (const expected of [
    'Strict-Transport-Security "max-age=31536000; includeSubDomains"',
    'X-Content-Type-Options "nosniff"',
    'X-Frame-Options "DENY"',
    'Referrer-Policy "no-referrer"',
    'Permissions-Policy "camera=(self), microphone=(self), display-capture=(self), geolocation=()"',
    'Cross-Origin-Opener-Policy "same-origin"',
    'Cross-Origin-Resource-Policy "same-origin"',
    '-Server',
  ]) assert.ok(configuration.split('\n').some(line => line.trim() === expected), expected);
  const policy = configuration.match(/^\s*\?Content-Security-Policy "(.+)"$/m);
  assert.ok(policy, 'The content security policy is a default (?): handler policies such as the download sandbox must reach the browser');
  assert.match(policy[1], /^default-src 'self'; .*frame-ancestors 'none'; .*connect-src 'self'; font-src 'self'$/);
  assert.equal((configuration.match(/Content-Security-Policy/g) ?? []).length, 1);
});

test('Caddy bounds request setup without imposing an upgraded WebSocket write deadline', () => {
  assert.match(configuration, /^\s*read_header 10s$/m);
  assert.match(configuration, /^\s*read_body 30s$/m);
  assert.match(configuration, /^\s*idle 2m$/m);
  assert.match(configuration, /^\s*max_header_size 16KB$/m);
  assert.doesNotMatch(configuration, /^\s*write\b/m);
});
