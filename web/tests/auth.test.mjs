import assert from 'node:assert/strict';
import test from 'node:test';
import { loadTypeScript } from './native-fixtures.mjs';

const REFRESH_MS = 12 * 60 * 1000;
const REPLAY_MS = 2250;
const RETRY_MS = 3000;
const RETRY_WINDOW_MS = 15000;
const superseded = /Authentication request superseded/;
const sessionId = '00000000-0000-4000-8000-000000000001';

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

async function flush() {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
}

let issued = 0;

/** A sign-in or refresh answer: a new opaque token and the expiry the server states for it. */
function session(name, expiresAtMs = 900_000) {
  issued += 1;
  return {
    token: `opaque-${name}-${issued}`,
    session_id: sessionId,
    expires_at: new Date(expiresAtMs).toISOString(),
    user: { id: name, email: `${name}@example.test`, display_name: name },
  };
}

function response(data, status = 200) {
  return {
    ok: status >= 200 && status < 300,
    status,
    json: async () => data,
    clone() {
      return response(data, status);
    },
  };
}

class AuthenticatorAttestationResponse {
  clientDataJSON = new Uint8Array([1, 2]).buffer;
  attestationObject = new Uint8Array([3, 4]).buffer;
}

class AuthenticatorAssertionResponse {
  clientDataJSON = new Uint8Array([1, 2]).buffer;
  authenticatorData = new Uint8Array([3, 4]).buffer;
  signature = new Uint8Array([5, 6]).buffer;
  userHandle = new Uint8Array([7, 8]).buffer;
}

class PublicKeyCredential {
  id = 'credential';
  rawId = new Uint8Array([9, 10]).buffer;
  type = 'public-key';
  extensions = {};
  constructor(value = new AuthenticatorAssertionResponse()) {
    this.response = value;
  }
  getClientExtensionResults() {
    return this.extensions;
  }
}

function passkeyOptions(kind) {
  return {
    ceremony_id: `ceremony-${kind}`,
    ...(kind === 'login' ? { mediation: 'required' } : {}),
    publicKey:
      kind === 'register'
        ? {
            challenge: 'AQI',
            rp: { name: 'Test', id: 'localhost' },
            user: { id: 'AwQ', name: 'person@example.test', displayName: 'Person' },
            pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
            excludeCredentials: [{ type: 'public-key', id: 'BQY', transports: ['internal'] }],
            authenticatorSelection: {
              userVerification: 'required',
              residentKey: 'required',
              requireResidentKey: true,
            },
          }
        : {
            challenge: 'AQI',
            rpId: 'localhost',
            allowCredentials: [],
            userVerification: 'required',
            timeout: 60000,
          },
  };
}

async function fixture(t, { locks, random = 0 } = {}) {
  const requests = [];
  const queued = [];
  const timers = new Map();
  const changes = [];
  let nextTimer = 0;
  let now = 0;
  let wallNow = 0;
  const { AuthManager } = await loadTypeScript('src/auth.ts', {
    globals: {
      fetch: (url, options) => {
        requests.push({ url, options });
        assert.ok(queued.length, `Unexpected request: ${url}`);
        return Promise.resolve(queued.shift());
      },
      navigator: locks ? { locks } : {},
      Date: class extends Date {
        static now() {
          return wallNow;
        }
      },
      performance: { now: () => now },
      Math: Object.assign(Object.create(Math), { random: () => random }),
      setTimeout: (callback, milliseconds) => {
        const id = nextTimer++;
        timers.set(id, { callback, milliseconds, deadline: now + milliseconds });
        return id;
      },
      clearTimeout: (id) => timers.delete(id),
      atob,
      btoa,
      PublicKeyCredential,
      AuthenticatorAttestationResponse,
      AuthenticatorAssertionResponse,
    },
  });
  const auth = new AuthManager();
  auth.setOnChange((...args) => changes.push(args));
  t.after(() => auth.forgetSession());
  return {
    auth,
    requests,
    timers,
    changes,
    elapse: (milliseconds) => {
      now += milliseconds;
      wallNow += milliseconds;
    },
    moveWallClock: (milliseconds) => {
      wallNow += milliseconds;
    },
    session: (name, lifetimeSeconds = 900) => session(name, wallNow + lifetimeSeconds * 1000),
    enqueue: (value) => queued.push(value),
    async login(name = 'initial', lifetimeSeconds = 900) {
      queued.push(response(session(name, wallNow + lifetimeSeconds * 1000)));
      await auth.login(`${name}@example.test`, 'password');
    },
    async fire(milliseconds) {
      const timer = [...timers.entries()].find(([, value]) => value.milliseconds === milliseconds);
      assert.ok(timer, `Missing ${milliseconds}ms timer`);
      timers.delete(timer[0]);
      const elapsed = Math.max(0, timer[1].deadline - now);
      now += elapsed;
      wallNow += elapsed;
      timer[1].callback();
      await flush();
    },
  };
}

test('login validates identity and refreshes with the existing token-refresh notification', async (t) => {
  const f = await fixture(t);
  await f.login();
  assert.equal(f.auth.userId, 'initial');
  assert.deepEqual(f.changes, [[true, false]]);
  const rotated = { ...session('initial'), token: `${session('initial').token}-rotated` };
  f.enqueue(response(rotated));
  await f.fire(REFRESH_MS);
  assert.equal(f.auth.accessToken, rotated.token);
  assert.deepEqual(f.changes, [
    [true, false],
    [true, true],
  ]);
  assert.equal(f.timers.size, 1);
  const { signal, ...options } = f.requests[1].options;
  assert.ok(signal instanceof AbortSignal);
  assert.deepEqual(
    { url: f.requests[1].url, options },
    {
      url: '/api/auth/refresh',
      options: { method: 'POST', credentials: 'include' },
    },
  );
});

test('a refresh returning another account is an identity change rather than a socket renewal', async (t) => {
  const f = await fixture(t);
  await f.login('first');
  f.enqueue(response(f.session('second')));
  await f.fire(REFRESH_MS);
  assert.equal(f.auth.userId, 'second');
  assert.deepEqual(f.changes, [
    [true, false],
    [true, false],
  ]);
});

test('shared-cookie reconciliation preserves same-account membership and clears a signed-out tab', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response(f.session('initial')));
  await f.auth.reconcileSharedSession();
  assert.deepEqual(f.changes, [
    [true, false],
    [true, true],
  ]);
  f.enqueue(response(null, 401));
  await f.auth.reconcileSharedSession();
  assert.equal(f.auth.userId, null);
  assert.deepEqual(f.changes.at(-1), [false, false]);
  assert.equal(f.timers.size, 0);
});

test('a newer cross-tab hint fences an older cookie response before a replacement is accepted', async (t) => {
  const f = await fixture(t);
  await f.login('first');
  const old = deferred();
  f.enqueue(old.promise);
  const checking = f.auth.reconcileSharedSession();
  f.auth.invalidateSharedSession();
  f.enqueue(response(f.session('second')));
  await f.auth.reconcileSharedSession();
  old.resolve(response(f.session('retired')));
  await checking;
  assert.equal(f.auth.userId, 'second');
  assert.deepEqual(f.changes, [
    [true, false],
    [true, false],
  ]);
});

test('shared-cookie reconciliation bounds failure and never leaves the old account active', async (t) => {
  const f = await fixture(t);
  await f.login();
  const never = deferred();
  f.enqueue(never.promise);
  const checking = f.auth.reconcileSharedSession();
  await f.fire(10000);
  await checking;
  assert.equal(f.auth.isLoggedIn, false);
  never.resolve(response(f.session('late')));
  await flush();
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.timers.size, 0);
});

test('session mutation hints carry no payload and late retired successes still announce possible cookie changes', async (t) => {
  const f = await fixture(t);
  const hints = [];
  f.auth.setSessionMutationHandler((...args) => hints.push(args));
  const old = deferred();
  f.enqueue(old.promise);
  const pending = assert.rejects(f.auth.login('old@example.test', 'secret'), superseded);
  f.auth.invalidateSharedSession();
  old.resolve(response(f.session('old')));
  await pending;
  assert.deepEqual(hints, [[]]);
  await f.login('new');
  assert.deepEqual(hints, [[], []]);
  f.enqueue(response(null, 204));
  const bearer = f.auth.accessToken;
  assert.equal(await f.auth.logout(), 'revoked');
  assert.equal(f.requests.at(-1).options.headers.Authorization, `Bearer ${bearer}`);
  assert.equal(f.requests.at(-1).options.headers['X-Logout-Session'], sessionId);
  assert.equal(f.requests.at(-1).options.credentials, 'include');
  assert.deepEqual(hints, [[], [], []]);
});

test('a browser with no selected session cannot sign out an unrecognized shared cookie', async (t) => {
  const f = await fixture(t);
  assert.equal(await f.auth.logout(), 'no-credential');
  assert.equal(f.requests.length, 0);
});

test('expiry sends only the refresh cookie and the displayed session handle on logout', async (t) => {
  const f = await fixture(t);
  await f.login('initial', 15);
  f.elapse(15_000);
  f.enqueue(response(null, 204));
  assert.equal(await f.auth.logout(), 'revoked');
  assert.equal(f.requests.length, 2);
  const { headers, credentials } = f.requests[1].options;
  assert.deepEqual(headers, { 'X-Logout-Session': sessionId });
  assert.equal(credentials, 'include');
  assert.equal(f.auth.isLoggedIn, false);
});

for (const [status, outcome] of [
  [204, 'revoked'],
  [401, 'no-credential'],
]) {
  test(`a rejected bearer followed by a cookie logout returning ${status} yields ${outcome}`, async (t) => {
    const f = await fixture(t);
    await f.login();
    const bearer = f.auth.accessToken;
    f.enqueue(response(null, 401));
    f.enqueue(response(null, status));
    assert.equal(await f.auth.logout(), outcome);
    const [first, second] = f.requests.slice(1);
    assert.equal(first.url, '/api/auth/logout');
    assert.equal(second.url, first.url);
    assert.deepEqual(first.options.headers, {
      'X-Logout-Session': sessionId,
      Authorization: `Bearer ${bearer}`,
    });
    assert.deepEqual(second.options.headers, { 'X-Logout-Session': sessionId });
    assert.equal(f.auth.isLoggedIn, false);
  });
}

test('a switched session is reconciled without requesting its logout', async (t) => {
  const f = await fixture(t);
  await f.login();
  const replacement = {
    ...f.session('initial'),
    session_id: '00000000-0000-4000-8000-000000000002',
  };
  f.enqueue(response(null, 401));
  f.enqueue(response(null, 409));
  f.enqueue(response(replacement));
  await assert.rejects(f.auth.logout(), /browser switched sessions/);
  assert.deepEqual(
    f.requests.slice(1).map(({ url }) => url),
    ['/api/auth/logout', '/api/auth/logout', '/api/auth/refresh'],
  );
  assert.equal(f.requests[2].options.headers['X-Logout-Session'], sessionId);
  assert.equal(f.auth.accessToken, replacement.token);
});

test('waiting for a session mutation lock expires before fetch without creating an uncertain session', async (t) => {
  const waiting = deferred();
  let release;
  let calls = 0;
  const f = await fixture(t, {
    locks: {
      request: (_name, _options, callback) => {
        if (calls++ > 0) return callback();
        release = callback;
        return waiting.promise;
      },
    },
  });
  const failed = assert.rejects(f.auth.login('old@example.test', 'secret'), /before it was sent/);
  await f.fire(20000);
  await failed;
  await assert.rejects(release(), { name: 'AbortError' });
  waiting.resolve();
  assert.equal(f.requests.length, 0);
  await f.login('new');
  assert.equal(f.auth.userId, 'new');
});

test('focus reconciliation is unavailable while a local passkey challenge or session request owns intent', async (t) => {
  const f = await fixture(t);
  const pending = deferred();
  f.enqueue(pending.promise);
  const start = f.auth.passkeyLoginStart();
  assert.equal(f.auth.canCheckSharedSession, false);
  pending.resolve(response(passkeyOptions('login')));
  await start;
  assert.equal(f.auth.canCheckSharedSession, false);
  f.auth.cancelPasskeyAttempt();
  assert.equal(f.auth.canCheckSharedSession, true);
});

for (const action of ['login', 'register', 'restore']) {
  test(`forgetSession retires a pending ${action} response`, async (t) => {
    const f = await fixture(t);
    const gate = deferred();
    f.enqueue(gate.promise);
    const pending =
      action === 'restore'
        ? f.auth.tryRestore()
        : action === 'register'
          ? f.auth.register('person@example.test', 'Person', 'password')
          : f.auth.login('person@example.test', 'password');
    const settled = action === 'restore' ? pending : assert.rejects(pending, superseded);
    f.auth.forgetSession();
    gate.resolve(response(session('retired')));
    if (action === 'restore') assert.equal(await settled, 'superseded');
    else await settled;
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.auth.accessToken, null);
    assert.equal(f.timers.size, 0);
    assert.deepEqual(f.changes, [[false, false]]);
  });
}

for (const boundary of ['response', 'body']) {
  test(`newer login wins when the older ${boundary} resolves last`, async (t) => {
    const f = await fixture(t);
    const gate = deferred();
    f.enqueue(
      boundary === 'response' ? gate.promise : { ...response(null), json: () => gate.promise },
    );
    const pending = assert.rejects(f.auth.login('old@example.test', 'password'), superseded);
    await flush();
    await f.login('new');
    gate.resolve(boundary === 'response' ? response(session('old')) : session('old'));
    await pending;
    assert.equal(f.auth.userId, 'new');
    assert.deepEqual(f.changes, [[true, false]]);
    assert.equal(f.timers.size, 1);
  });
}

test('a late restore cannot overwrite an interactive login', async (t) => {
  const f = await fixture(t);
  const body = deferred();
  f.enqueue({ ...response(null), json: () => body.promise });
  const restore = f.auth.tryRestore();
  await flush();
  await f.login('new');
  body.resolve(session('old'));
  assert.equal(await restore, 'superseded');
  assert.equal(f.auth.userId, 'new');
});

test('late logout success cannot clear a newer login', async (t) => {
  const f = await fixture(t);
  await f.login();
  const gate = deferred();
  f.enqueue(gate.promise);
  const logout = assert.rejects(f.auth.logout(), superseded);
  await f.login('new');
  gate.resolve(response(null, 204));
  await logout;
  assert.equal(f.auth.userId, 'new');
  assert.deepEqual(f.changes, [
    [true, false],
    [true, false],
  ]);
});

for (const failure of ['http', 'unexpected-success-status', 'network']) {
  test(`failed logout (${failure}) preserves identity and resumes refresh`, async (t) => {
    const f = await fixture(t);
    await f.login();
    const gate = deferred();
    f.enqueue(gate.promise);
    const logout = assert.rejects(
      f.auth.logout(),
      failure === 'network' ? /offline/ : /could not revoke/,
    );
    assert.equal(f.timers.size, 1, 'logout owns a bounded request watchdog');
    if (failure === 'network') gate.reject(new Error('offline'));
    else gate.resolve(response(null, failure === 'http' ? 500 : 200));
    await logout;
    assert.equal(f.auth.userId, 'initial');
    assert.equal(f.timers.size, 1);
    assert.deepEqual(f.changes, [[true, false]]);
  });
}

for (const outcome of ['success', 'failure', 'network', 'body']) {
  test(`retired scheduled refresh (${outcome}) cannot change a newer login`, async (t) => {
    const f = await fixture(t);
    await f.login();
    const gate = deferred();
    f.enqueue(outcome === 'body' ? { ...response(null), json: () => gate.promise } : gate.promise);
    await f.fire(REFRESH_MS);
    await f.login('new');
    if (outcome === 'network') gate.reject(new Error('offline'));
    else
      gate.resolve(
        outcome === 'body'
          ? session('old')
          : response(session('old'), outcome === 'failure' ? 403 : 200),
      );
    await flush();
    assert.equal(f.auth.userId, 'new');
    assert.deepEqual(f.changes, [
      [true, false],
      [true, false],
    ]);
    assert.equal(f.timers.size, 1);
  });
}

test('successful logout retires an in-flight scheduled refresh', async (t) => {
  const f = await fixture(t);
  await f.login();
  const gate = deferred();
  f.enqueue(gate.promise);
  await f.fire(REFRESH_MS);
  f.enqueue(response(null, 204));
  await f.auth.logout();
  gate.resolve(response(session('retired')));
  await flush();
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.timers.size, 0);
  assert.deepEqual(f.changes, [
    [true, false],
    [false, false],
  ]);
});

test('a refresh retired while waiting for its Web Lock does not fetch', async (t) => {
  const waiting = deferred();
  const names = [];
  const f = await fixture(t, {
    locks: {
      request: async (name, options, request) => {
        assert.ok(options.signal instanceof AbortSignal);
        names.push(name);
        await waiting.promise;
        return request();
      },
    },
  });
  const restore = f.auth.tryRestore();
  f.auth.forgetSession();
  waiting.resolve();
  assert.equal(await restore, 'superseded');
  assert.deepEqual(names, ['simplestchat-refresh-v1']);
  assert.equal(f.requests.length, 0);
});

test('exact Invalid token refresh rejection retries after the existing replay grace under Web Locks', async (t) => {
  const names = [];
  const f = await fixture(t, {
    locks: {
      request: async (name, options, request) => {
        assert.ok(options.signal instanceof AbortSignal);
        names.push(name);
        return request();
      },
    },
  });
  f.enqueue(response({ error: 'Invalid token' }, 401));
  const restore = f.auth.tryRestore();
  await flush();
  assert.equal(f.requests.length, 1);
  f.enqueue(response(session('restored')));
  await f.fire(REPLAY_MS);
  assert.equal(await restore, 'restored');
  assert.deepEqual(names, ['simplestchat-refresh-v1', 'simplestchat-refresh-v1']);
  assert.equal(f.auth.userId, 'restored');
});

test('retirement during replay grace prevents a second refresh request', async (t) => {
  const f = await fixture(t);
  f.enqueue(response({ error: 'Invalid token' }, 401));
  const restore = f.auth.tryRestore();
  await flush();
  f.auth.forgetSession();
  assert.equal(await restore, 'superseded');
  assert.equal(f.requests.length, 1);
  assert.equal(f.timers.size, 0);
});

test('other refresh failures do not replay and clear only the current session', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response({ error: 'Expired token' }, 401));
  await f.fire(REFRESH_MS);
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.requests.length, 2);
  assert.equal(f.timers.size, 0);
});

for (const failure of [500, 502, 503, 504, 'network']) {
  test(`scheduled refresh preserves identity through ${failure} and retries in place`, async (t) => {
    const f = await fixture(t);
    await f.login();
    const accepted = f.auth.accessToken;
    const gate = deferred();
    f.enqueue(gate.promise);
    await f.fire(REFRESH_MS);
    if (failure === 'network') gate.reject(new TypeError('Failed to fetch'));
    else gate.resolve(response({ error: 'temporarily unavailable' }, failure));
    await flush();
    assert.equal(f.auth.accessToken, accepted);
    assert.deepEqual(f.changes, [[true, false]]);
    assert.equal(f.requests.length, 2);
    assert.deepEqual(
      [...f.timers.values()].map((timer) => timer.milliseconds).sort((a, b) => a - b),
      [RETRY_MS, RETRY_WINDOW_MS],
    );

    const refreshed = f.session('initial');
    f.enqueue(response(refreshed));
    await f.fire(RETRY_MS);
    assert.equal(f.auth.accessToken, refreshed.token);
    assert.deepEqual(f.changes, [
      [true, false],
      [true, true],
    ]);
    assert.equal(f.requests.length, 3);
    assert.equal(f.timers.size, 1);
  });
}

test('scheduled refresh jitter is bounded and never retries immediately', async (t) => {
  const f = await fixture(t, { random: 0.999 });
  await f.login();
  f.enqueue(response(null, 503));
  await f.fire(REFRESH_MS);
  assert.ok([...f.timers.values()].some((timer) => timer.milliseconds === RETRY_MS + 249));
  assert.equal(f.requests.length, 2);
});

test('scheduled refresh stops after three actual requests', async (t) => {
  const f = await fixture(t);
  await f.login();
  for (const delay of [REFRESH_MS, RETRY_MS, RETRY_MS]) {
    f.enqueue(response(null, 503));
    await f.fire(delay);
  }
  assert.equal(f.requests.filter((request) => request.url === '/api/auth/refresh').length, 3);
  assert.equal(f.auth.isLoggedIn, false);
  assert.deepEqual(f.changes, [
    [true, false],
    [false, false],
  ]);
  assert.equal(f.timers.size, 0);
});

for (const boundary of ['response', 'body']) {
  test(`scheduled refresh rejects a successful ${boundary} at the exact retention deadline`, async (t) => {
    const f = await fixture(t);
    await f.login();
    const gate = deferred();
    f.enqueue(boundary === 'body' ? { ...response(null), json: () => gate.promise } : gate.promise);
    await f.fire(REFRESH_MS);
    f.elapse(RETRY_WINDOW_MS);
    gate.resolve(boundary === 'body' ? f.session('late') : response(f.session('late')));
    await flush();
    assert.equal(f.auth.isLoggedIn, false);
    assert.deepEqual(f.changes, [
      [true, false],
      [false, false],
    ]);
    assert.equal(f.timers.size, 0);
    assert.equal(f.requests[1].options.signal.aborted, true);
  });
}

test('scheduled refresh watchdog aborts a request that never settles', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(new Promise(() => {}));
  await f.fire(REFRESH_MS);
  await f.fire(RETRY_WINDOW_MS);
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.requests[1].options.signal.aborted, true);
  assert.equal(f.timers.size, 0);
});

test('the stated expiry caps retention despite a backwards wall clock', async (t) => {
  const f = await fixture(t);
  // A ten-second token refreshes after eight seconds and expires two later.
  await f.login('initial', 10);
  f.enqueue(response(null, 503));
  await f.fire(8000);
  f.moveWallClock(-60_000);
  await f.fire(2000);
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.requests.length, 2);
  assert.equal(f.timers.size, 0);
});

test('wall-clock retention deadline covers a suspended monotonic clock', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response(null, 503));
  await f.fire(REFRESH_MS);
  f.moveWallClock(RETRY_WINDOW_MS);
  await f.fire(RETRY_MS);
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.requests.length, 2, 'no retry after the fixed wall deadline');
  assert.equal(f.timers.size, 0);
});

test('the stated wall-clock expiry also fences a pending successful refresh', async (t) => {
  const f = await fixture(t);
  await f.login('initial', 10);
  const gate = deferred();
  f.enqueue(gate.promise);
  await f.fire(8000);
  f.moveWallClock(2000);
  gate.resolve(response(f.session('late')));
  await flush();
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.timers.size, 0);
});

test("the refresh is scheduled from the server's expiry", async (t) => {
  const f = await fixture(t);
  // A ten-minute token refreshes after eight minutes; the token text is never read.
  await f.login('initial', 600);
  assert.deepEqual(
    [...f.timers.values()].map((timer) => timer.milliseconds),
    [480_000],
  );
  // The refresh answers with fifteen minutes from the moment it lands.
  const refreshed = f.session('initial', 480 + 900);
  f.enqueue(response(refreshed));
  await f.fire(480_000);
  assert.equal(f.auth.accessToken, refreshed.token);
  assert.deepEqual(
    [...f.timers.values()].map((timer) => timer.milliseconds),
    [REFRESH_MS],
  );
});

test("a local clock behind the server's still refreshes within twelve minutes", async (t) => {
  const f = await fixture(t);
  // An hour of stated lifetime here may be fifteen minutes on the server's clock.
  await f.login('initial', 3600);
  assert.deepEqual(
    [...f.timers.values()].map((timer) => timer.milliseconds),
    [REFRESH_MS],
  );
});

for (const expiry of [undefined, 'soon', '2026-13-45T99:99:99Z', 900]) {
  test(`a sign-in stating ${JSON.stringify(expiry) ?? 'no'} expiry is refused`, async (t) => {
    const f = await fixture(t);
    f.enqueue(response({ ...session('opaque'), expires_at: expiry }));
    await assert.rejects(f.auth.login('opaque@example.test', 'password'), {
      name: 'SessionOutcomeUnknownError',
    });
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.auth.accessToken, null);
    assert.equal(f.timers.size, 0);
  });
}

test('failed interactive logout preserves the original retry budget and cooldown', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response(null, 503));
  await f.fire(REFRESH_MS);
  const expiryTimer = [...f.timers.values()].find(
    (timer) => timer.milliseconds === RETRY_WINDOW_MS,
  );
  f.elapse(1000);
  f.enqueue(response(null, 500));
  await assert.rejects(f.auth.logout(), /could not revoke/);
  assert.ok([...f.timers.values()].includes(expiryTimer), 'the original watchdog remains armed');
  assert.equal(f.requests[1].options.signal.aborted, true);
  for (const delay of [RETRY_MS - 1000, RETRY_MS]) {
    f.enqueue(response(null, 503));
    await f.fire(delay);
  }
  assert.equal(f.requests.filter((request) => request.url === '/api/auth/refresh').length, 3);
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.timers.size, 0);
});

test('retention expiry during an interactive login cannot resurrect the old session', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response(null, 503));
  await f.fire(REFRESH_MS);
  const gate = deferred();
  f.enqueue(gate.promise);
  const login = assert.rejects(f.auth.login('new@example.test', 'password'), superseded);
  await f.fire(RETRY_WINDOW_MS);
  gate.resolve(response(f.session('late')));
  await login;
  assert.equal(f.auth.isLoggedIn, false);
  assert.deepEqual(f.changes, [
    [true, false],
    [false, false],
  ]);
  assert.equal(f.timers.size, 0);
});

test('a replaced session is immune to retired retry and expiry callbacks', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response(null, 503));
  await f.fire(REFRESH_MS);
  const retired = [...f.timers.values()].map((timer) => timer.callback);
  await f.login('new');
  for (const callback of retired) callback();
  await flush();
  assert.equal(f.auth.userId, 'new');
  assert.equal(f.requests.length, 3);
  assert.deepEqual(f.changes, [
    [true, false],
    [true, false],
  ]);
  assert.equal(f.timers.size, 1);
});

for (const status of [401, 403, 429]) {
  test(`scheduled refresh ${status} remains terminal without a transient retry`, async (t) => {
    const f = await fixture(t);
    await f.login();
    f.enqueue(response({ error: 'Access denied' }, status));
    await f.fire(REFRESH_MS);
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.requests.length, 2);
    assert.equal(f.timers.size, 0);
  });
}

test('scheduled refresh counts exact-401 replay confirmation within its three-request cap', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response({ error: 'Invalid token' }, 401));
  await f.fire(REFRESH_MS);
  f.enqueue(response(null, 503));
  await f.fire(REPLAY_MS);
  f.enqueue(response(null, 503));
  await f.fire(RETRY_MS);
  assert.equal(f.requests.filter((request) => request.url === '/api/auth/refresh').length, 3);
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.timers.size, 0);
});

test('scheduled refresh still accepts the exact-401 replay-confirmation successor', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response({ error: 'Invalid token' }, 401));
  await f.fire(REFRESH_MS);
  f.enqueue(response(f.session('successor')));
  await f.fire(REPLAY_MS);
  assert.equal(f.auth.userId, 'successor');
  assert.deepEqual(f.changes, [
    [true, false],
    [true, false],
  ]);
  assert.equal(f.timers.size, 1);
});

for (const boundary of ['response', 'body']) {
  test(`expired refresh ${boundary} cannot start a new exact-401 replay delay`, async (t) => {
    const f = await fixture(t);
    await f.login();
    const gate = deferred();
    f.enqueue(
      boundary === 'body'
        ? { ...response(null, 401), clone: () => ({ json: () => gate.promise }) }
        : gate.promise,
    );
    await f.fire(REFRESH_MS);
    f.moveWallClock(RETRY_WINDOW_MS);
    gate.resolve(
      boundary === 'body' ? { error: 'Invalid token' } : response({ error: 'Invalid token' }, 401),
    );
    await flush();
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.requests.length, 2, 'the first refresh is the only refresh request');
    assert.equal(f.timers.size, 0, 'no replay delay is installed after the wall deadline');
  });
}

for (const malformed of [{ token: 'incomplete' }, null]) {
  test(`scheduled refresh malformed successful body ${JSON.stringify(malformed)} is terminal`, async (t) => {
    const f = await fixture(t);
    await f.login();
    f.enqueue(response(malformed));
    await f.fire(REFRESH_MS);
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.requests.length, 2);
    assert.equal(f.timers.size, 0);
  });
}

test('initial restore does not gain scheduled-refresh retry behavior', async (t) => {
  const f = await fixture(t);
  f.enqueue(response(null, 503));
  assert.equal(await f.auth.tryRestore(), 'unavailable');
  assert.equal(f.requests.length, 1);
  assert.equal(f.timers.size, 0);
  assert.deepEqual(f.changes, []);
});

for (const failure of ['503', 'network', 'timeout']) {
  test(`saved sign-in reports ${failure} as unavailable and a manual retry restores the cookie session`, async (t) => {
    const f = await fixture(t);
    const pending = deferred();
    f.enqueue(failure === '503' ? response(null, 503) : pending.promise);
    const restore = f.auth.tryRestore();
    await flush();
    if (failure === 'network') pending.reject(new TypeError('Network unavailable'));
    if (failure === 'timeout') await f.fire(10000);
    assert.equal(await restore, 'unavailable');
    assert.equal(f.auth.restoreState, 'unavailable');
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.requests.length, 1, 'unavailability never starts an automatic retry');
    assert.equal(f.timers.size, 0);

    f.enqueue(response(session('saved-account')));
    assert.equal(await f.auth.tryRestore(), 'restored');
    assert.equal(f.auth.restoreState, 'restored');
    assert.equal(f.auth.userId, 'saved-account');
    assert.deepEqual(
      f.requests.map(({ url }) => url),
      ['/api/auth/refresh', '/api/auth/refresh'],
    );
    pending.resolve(response(session('retired')));
    await flush();
    assert.equal(f.auth.userId, 'saved-account', 'a timed-out response cannot replace the retry');
  });
}

test('an authoritative missing session is distinguishable from unavailable saved sign-in', async (t) => {
  const f = await fixture(t);
  f.enqueue(response({ error: 'No session' }, 401));
  assert.equal(await f.auth.tryRestore(), 'unauthenticated');
  assert.equal(f.auth.restoreState, 'unauthenticated');
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.requests.length, 1);
  assert.equal(f.timers.size, 0);
});

for (const body of ['incomplete', 'invalid-json']) {
  test(`an ${body} successful restore is unavailable rather than authoritative sign-out`, async (t) => {
    const f = await fixture(t);
    f.enqueue(
      body === 'incomplete'
        ? response({ token: 'unusable', user: {} })
        : {
            ...response(null),
            json: async () => {
              throw new SyntaxError('Invalid JSON');
            },
          },
    );
    assert.equal(await f.auth.tryRestore(), 'unavailable');
    assert.equal(f.auth.restoreState, 'unavailable');
    assert.equal(f.auth.isLoggedIn, false);
    f.enqueue(response(session('saved-account')));
    assert.equal(await f.auth.tryRestore(), 'restored');
    assert.equal(f.auth.userId, 'saved-account');
  });
}

test('interactive sign-in synchronously supersedes saved-session recovery and late bodies cannot restore its UI', async (t) => {
  const f = await fixture(t);
  const states = [];
  f.auth.setOnRestoreStateChange((state) => states.push(state));
  const body = deferred();
  f.enqueue({ ...response(null), json: () => body.promise });
  const restore = f.auth.tryRestore();
  await flush();
  f.enqueue(response(session('interactive')));
  const login = f.auth.login('interactive@example.test', 'password');
  assert.equal(f.auth.restoreState, 'superseded');
  assert.deepEqual(states, ['checking', 'superseded']);
  await login;
  body.resolve(session('late-cookie'));
  assert.equal(await restore, 'superseded');
  assert.equal(f.auth.userId, 'interactive');
  assert.deepEqual(states, ['checking', 'superseded']);
});

test('cross-tab authentication and passkey intent clear an unavailable recovery prompt synchronously', async (t) => {
  const f = await fixture(t);
  const states = [];
  f.auth.setOnRestoreStateChange((state) => states.push(state));
  f.enqueue(response(null, 503));
  assert.equal(await f.auth.tryRestore(), 'unavailable');
  f.auth.invalidateSharedSession();
  assert.equal(f.auth.restoreState, 'superseded');
  f.enqueue(response(session('other-tab')));
  await f.auth.reconcileSharedSession();
  assert.equal(f.auth.userId, 'other-tab');
  assert.deepEqual(states, ['checking', 'unavailable', 'superseded', 'checking', 'restored']);

  f.enqueue(response(null, 503));
  assert.equal(await f.auth.tryRestore(), 'unavailable');
  f.enqueue(response(passkeyOptions('login')));
  const challenge = f.auth.passkeyLoginStart();
  assert.equal(f.auth.restoreState, 'superseded');
  await challenge;
});

test('restore observers cannot break authentication or hide a newer interactive identity', async (t) => {
  const f = await fixture(t);
  f.auth.setOnRestoreStateChange(() => {
    throw new Error('Status rendering failed');
  });
  f.enqueue(response(session('saved-account')));
  assert.equal(await f.auth.tryRestore(), 'restored');
  assert.equal(f.auth.userId, 'saved-account');

  let login;
  f.auth.setOnRestoreStateChange((state) => {
    if (state === 'checking') login = f.auth.login('interactive@example.test', 'password');
  });
  f.enqueue(response(session('interactive')));
  assert.equal(await f.auth.tryRestore(), 'superseded');
  await login;
  assert.equal(f.auth.userId, 'interactive');
  assert.equal(f.requests.length, 2, 'a retired restore never fetches after observer sign-in');
});

test('a restore outcome superseded by its observer cannot finish newer startup UI work', async (t) => {
  const f = await fixture(t);
  let login;
  f.auth.setOnRestoreStateChange((state) => {
    if (state === 'unavailable') login = f.auth.login('interactive@example.test', 'password');
  });
  f.enqueue(response(null, 503));
  f.enqueue(response(session('interactive')));
  assert.equal(await f.auth.tryRestore(), 'superseded');
  await login;
  assert.equal(f.auth.userId, 'interactive');
  assert.equal(f.auth.restoreState, 'superseded');
});

for (const status of [503, 401]) {
  test(`shared-cookie reconciliation publishes ${status === 401 ? 'authoritative sign-out' : 'unavailability'} while clearing old identity`, async (t) => {
    const f = await fixture(t);
    await f.login('old-account');
    const states = [];
    f.auth.setOnRestoreStateChange((state) => states.push(state));
    f.enqueue(response({ error: status === 401 ? 'No session' : 'Unavailable' }, status));
    assert.equal(await f.auth.reconcileSharedSession(), undefined);
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.auth.restoreState, status === 401 ? 'unauthenticated' : 'unavailable');
    assert.deepEqual(states, ['checking', status === 401 ? 'unauthenticated' : 'unavailable']);
    assert.deepEqual(f.changes, [
      [true, false],
      [false, false],
    ]);
    assert.equal(f.timers.size, 0);
  });
}

test('shared authoritative sign-out completes saved-session checking after superseding startup', async (t) => {
  const f = await fixture(t);
  const states = [];
  f.auth.setOnRestoreStateChange((state) => states.push(state));
  const body = deferred();
  f.enqueue({ ...response(null), json: () => body.promise });
  const startup = f.auth.tryRestore();
  await flush();
  f.enqueue(response({ error: 'No session' }, 401));
  await f.auth.reconcileSharedSession();
  assert.equal(await startup, 'superseded');
  assert.equal(f.auth.restoreState, 'unauthenticated');
  assert.deepEqual(states, ['checking', 'unauthenticated']);
  body.resolve(session('retired-startup'));
  await flush();
  assert.equal(f.auth.restoreState, 'unauthenticated');
  assert.equal(f.auth.isLoggedIn, false);
});

test('a shared-cookie result arriving after interactive sign-in cannot publish stale recovery UI', async (t) => {
  const f = await fixture(t);
  const states = [];
  f.auth.setOnRestoreStateChange((state) => states.push(state));
  const body = deferred();
  f.enqueue({ ...response(null), json: () => body.promise });
  const shared = f.auth.reconcileSharedSession();
  await flush();
  await f.login('interactive');
  body.resolve(session('retired-shared'));
  await shared;
  assert.equal(f.auth.userId, 'interactive');
  assert.equal(f.auth.restoreState, 'superseded');
  assert.deepEqual(states, ['checking', 'superseded']);
});

test('clearing identity during a shared check cannot publish over reentrant interactive sign-in', async (t) => {
  const f = await fixture(t);
  await f.login('old-account');
  const states = [];
  let login;
  f.auth.setOnRestoreStateChange((state) => states.push(state));
  f.auth.setOnChange((loggedIn) => {
    if (!loggedIn) login = f.auth.login('interactive@example.test', 'password');
  });
  f.enqueue(response(null, 503));
  f.enqueue(response(session('interactive')));
  await f.auth.reconcileSharedSession();
  await login;
  f.auth.setOnChange(() => {});
  assert.equal(f.auth.userId, 'interactive');
  assert.equal(f.auth.restoreState, 'superseded');
  assert.deepEqual(states, ['checking', 'superseded']);
});

test('scheduled refresh owns one abortable Web Lock wait and never fetches after expiry', async (t) => {
  let lockRequests = 0;
  let waitingSignal;
  let release;
  const f = await fixture(t, {
    locks: {
      request: (name, options, request) => {
        assert.equal(name, 'simplestchat-refresh-v1');
        assert.ok(options.signal instanceof AbortSignal);
        lockRequests += 1;
        if (lockRequests === 1) return request();
        waitingSignal = options.signal;
        return new Promise((resolve, reject) => {
          const abort = () => reject(new Error('Lock request aborted'));
          options.signal.addEventListener('abort', abort, { once: true });
          release = async () => {
            options.signal.removeEventListener('abort', abort);
            try {
              resolve(await request());
            } catch (error) {
              reject(error);
            }
          };
        });
      },
    },
  });
  await f.login();
  await f.fire(REFRESH_MS);
  assert.equal(lockRequests, 2);
  assert.equal(f.requests.length, 1);
  assert.equal(f.timers.size, 1);
  await f.fire(RETRY_WINDOW_MS);
  assert.equal(waitingSignal.aborted, true);
  await release();
  await flush();
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(lockRequests, 2);
  assert.equal(f.requests.length, 1);
  assert.equal(f.timers.size, 0);
});

test('malformed successful authentication clears local identity and requires reload before another attempt', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response({ token: 'new', user: { id: 'new' } }));
  await assert.rejects(f.auth.login('new@example.test', 'password'), {
    name: 'SessionOutcomeUnknownError',
  });
  assert.equal(f.auth.userId, null);
  assert.equal(f.auth.accessToken, null);
  assert.equal(f.timers.size, 0);
  await assert.rejects(f.auth.login('again@example.test', 'password'), {
    name: 'SessionOutcomeUnknownError',
  });
  assert.equal(
    f.requests.length,
    2,
    'an uncertain cookie cannot be overwritten by another local intent',
  );
});

test('conclusive HTTP rejection remains retryable even when the error body is malformed', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.enqueue(response({ error: { unexpected: true } }, 401));
  await assert.rejects(f.auth.login('new@example.test', 'password'), /^Error: Login failed$/);
  assert.equal(f.auth.userId, 'initial');
  assert.equal(f.timers.size, 1);
});

test('failed logout preserves the original refresh deadline instead of extending the token lifetime', async (t) => {
  const f = await fixture(t);
  await f.login();
  f.elapse(REFRESH_MS - 1000);
  f.enqueue(response(null, 500));
  await assert.rejects(f.auth.logout(), /could not revoke/);
  assert.equal([...f.timers.values()][0].milliseconds, 1000);
  f.enqueue(response(session('refreshed')));
  await f.fire(1000);
  assert.equal(f.auth.userId, 'refreshed');
});

test('recovery session retirement from an auth callback leaves no new refresh timer', async (t) => {
  const f = await fixture(t);
  f.auth.setOnChange((loggedIn) => {
    if (loggedIn) f.auth.forgetSession();
  });
  await f.login();
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.timers.size, 0);
});

for (const kind of ['register', 'login']) {
  test(`passkey ${kind} preserves binary serialization and consumes its ceremony once`, async (t) => {
    const f = await fixture(t);
    const options = passkeyOptions(kind);
    const original = structuredClone(options);
    f.enqueue(response(options));
    const decoded =
      kind === 'register'
        ? await f.auth.passkeyRegisterStart('person@example.test', 'Person')
        : await f.auth.passkeyLoginStart();
    assert.deepEqual([...new Uint8Array(decoded.publicKey.challenge)], [1, 2]);
    assert.deepEqual(options, original, 'server JSON is not mutated');
    if (kind === 'login') {
      assert.deepEqual(JSON.parse(f.requests[0].options.body), {});
      assert.equal(f.requests[0].url, '/api/auth/passkey/login/start');
      assert.equal(decoded.mediation, 'required');
      assert.deepEqual(decoded.publicKey.allowCredentials, []);
    } else {
      assert.equal(decoded.publicKey.authenticatorSelection.residentKey, 'required');
      assert.equal(decoded.publicKey.authenticatorSelection.requireResidentKey, true);
      assert.equal(decoded.publicKey.authenticatorSelection.authenticatorAttachment, undefined);
    }
    const credential = new PublicKeyCredential(
      kind === 'register'
        ? new AuthenticatorAttestationResponse()
        : new AuthenticatorAssertionResponse(),
    );
    f.enqueue(response(session('passkey')));
    const finish = () =>
      kind === 'register'
        ? f.auth.passkeyRegisterFinish(credential)
        : f.auth.passkeyLoginFinish(credential);
    await finish();
    const body = JSON.parse(f.requests[1].options.body);
    assert.equal(body.ceremony_id, `ceremony-${kind}`);
    assert.equal(body.credential.rawId, 'CQo');
    assert.equal(body.credential.response.clientDataJSON, 'AQI');
    assert.equal(
      body.credential.response[kind === 'register' ? 'attestationObject' : 'authenticatorData'],
      'AwQ',
    );
    if (kind === 'login') assert.equal(body.credential.response.userHandle, 'Bwg');
    assert.equal(f.auth.userId, 'passkey');
    await assert.rejects(finish(), /was not started/);
    assert.equal(f.requests.length, 2);
  });

  test(`retired passkey ${kind} start cannot retain a ceremony`, async (t) => {
    const f = await fixture(t);
    const gate = deferred();
    f.enqueue(gate.promise);
    const pending = assert.rejects(
      kind === 'register'
        ? f.auth.passkeyRegisterStart('person@example.test', 'Person')
        : f.auth.passkeyLoginStart(),
      superseded,
    );
    f.auth.forgetSession();
    gate.resolve(response(passkeyOptions(kind)));
    await pending;
    await assert.rejects(
      kind === 'register'
        ? f.auth.passkeyRegisterFinish(new PublicKeyCredential())
        : f.auth.passkeyLoginFinish(new PublicKeyCredential()),
      /was not started/,
    );
    assert.equal(f.requests.length, 1);
  });

  test(`retired passkey ${kind} finish cannot replace a newer login`, async (t) => {
    const f = await fixture(t);
    f.enqueue(response(passkeyOptions(kind)));
    if (kind === 'register') await f.auth.passkeyRegisterStart('person@example.test', 'Person');
    else await f.auth.passkeyLoginStart();
    const gate = deferred();
    f.enqueue(gate.promise);
    const credential = new PublicKeyCredential();
    const pending = assert.rejects(
      kind === 'register'
        ? f.auth.passkeyRegisterFinish(credential)
        : f.auth.passkeyLoginFinish(credential),
      superseded,
    );
    await f.login('new');
    gate.resolve(response(session('passkey')));
    await pending;
    assert.equal(f.auth.userId, 'new');
  });
}

test('passkey options reject invalid mediation without retaining a ceremony', async (t) => {
  const f = await fixture(t);
  f.enqueue(response({ ...passkeyOptions('login'), mediation: { unexpected: true } }));
  await assert.rejects(f.auth.passkeyLoginStart(), /Unsupported passkey mediation/);
  await assert.rejects(f.auth.passkeyLoginFinish(new PublicKeyCredential()), /was not started/);
  assert.equal(f.requests.length, 1);
});

for (const extensions of [
  {},
  { credProps: { rk: true }, appid: false, unrelated: 'must-not-send' },
  { credProps: { rk: false, unexpected: 'must-not-send' } },
  { credProps: { rk: 'true' }, appid: 'false' },
]) {
  test(`passkey extension serialization permits only typed known properties: ${JSON.stringify(extensions)}`, async (t) => {
    const f = await fixture(t);
    f.enqueue(response(passkeyOptions('register')));
    await f.auth.passkeyRegisterStart('person@example.test', 'Person');
    const credential = new PublicKeyCredential(new AuthenticatorAttestationResponse());
    credential.extensions = extensions;
    f.enqueue(response(session('passkey')));
    await f.auth.passkeyRegisterFinish(credential);
    const sent = JSON.parse(f.requests[1].options.body).credential.clientExtensionResults;
    const expected = {};
    if (typeof extensions.credProps?.rk === 'boolean')
      expected.credProps = { rk: extensions.credProps.rk };
    if (typeof extensions.appid === 'boolean') expected.appid = extensions.appid;
    assert.deepEqual(sent, Object.keys(expected).length ? expected : undefined);
  });
}

for (const stalledStage of ['fetch', 'body', 'rejection-body', 'lock']) {
  test(`initial restore deadline covers ${stalledStage}, reports unavailable and refuses late adoption`, async (t) => {
    const pending = deferred();
    let lockCallback;
    let lockSignal;
    const f = await fixture(
      t,
      stalledStage === 'lock'
        ? {
            locks: {
              request: (_name, options, callback) => {
                lockCallback = callback;
                lockSignal = options.signal;
                return pending.promise;
              },
            },
          }
        : {},
    );
    const events = [];
    f.auth.setTelemetryHandler((event) => events.push(event));
    if (stalledStage === 'fetch') f.enqueue(pending.promise);
    else if (stalledStage === 'body') f.enqueue({ ...response(null), json: () => pending.promise });
    else if (stalledStage === 'rejection-body')
      f.enqueue({ ...response(null, 401), clone: () => ({ json: () => pending.promise }) });
    const restore = f.auth.tryRestore();
    await flush();
    await f.fire(10000);
    assert.equal(await restore, 'unavailable');
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(events.at(-1).outcome, 'timeout');
    assert.equal(events.at(-1).durationMs, 10000);
    if (stalledStage === 'lock') {
      assert.equal(lockSignal.aborted, true);
      assert.throws(lockCallback);
      pending.resolve(response(session('late')));
      assert.equal(f.requests.length, 0);
    } else {
      assert.equal(f.requests[0].options.signal.aborted, true);
      pending.resolve(stalledStage === 'fetch' ? response(session('late')) : session('late'));
    }
    await flush();
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.requests.length, stalledStage === 'lock' ? 0 : 1);
    assert.equal(f.timers.size, 0);
  });
}

test('restore checks wall deadline before accepting a late body even if watchdog has not run', async (t) => {
  const pending = deferred();
  const f = await fixture(t);
  f.enqueue({ ...response(null), json: () => pending.promise });
  const restore = f.auth.tryRestore();
  await flush();
  f.moveWallClock(10000);
  pending.resolve(session('late'));
  assert.equal(await restore, 'unavailable');
  assert.equal(f.auth.isLoggedIn, false);
  assert.equal(f.timers.size, 0);
});

test('telemetry callback failures cannot prevent restoring a valid session', async (t) => {
  const f = await fixture(t);
  f.auth.setTelemetryHandler(() => {
    throw new Error('collector failed');
  });
  f.enqueue(response(session('restored')));
  assert.equal(await f.auth.tryRestore(), 'restored');
  assert.equal(f.auth.userId, 'restored');
});

test('dismissed passkey challenge fetch is abortable and its late result cannot retain a ceremony', async (t) => {
  const pending = deferred();
  const f = await fixture(t);
  const controller = new AbortController();
  f.enqueue(pending.promise);
  const start = f.auth.passkeyLoginStart(controller.signal);
  const rejected = assert.rejects(start, superseded);
  assert.equal(f.requests[0].options.signal, controller.signal);
  controller.abort();
  f.auth.cancelPasskeyAttempt();
  pending.resolve(response(passkeyOptions('login')));
  await rejected;
  await assert.rejects(f.auth.passkeyLoginFinish(new PublicKeyCredential()), /was not started/);
  assert.equal(f.requests.length, 1);
});

for (const stage of ['fetch', 'body']) {
  test(`interactive authentication bounds stalled ${stage}, fences late adoption and refuses further authentication until reload`, async (t) => {
    const pending = deferred();
    const f = await fixture(t);
    f.enqueue(
      stage === 'fetch' ? pending.promise : { ...response(null), json: () => pending.promise },
    );
    const login = f.auth.login('fixture@example.test', 'password');
    const rejected = assert.rejects(login, { name: 'SessionOutcomeUnknownError' });
    await flush();
    await f.fire(20000);
    await rejected;
    assert.equal(f.requests[0].options.signal.aborted, true);
    assert.equal(f.auth.isLoggedIn, false);
    assert.equal(f.timers.size, 0);
    pending.resolve(stage === 'fetch' ? response(session('late')) : session('late'));
    await flush();
    assert.equal(f.auth.isLoggedIn, false);
    await assert.rejects(f.auth.register('new@example.test', 'New', 'password'), {
      name: 'SessionOutcomeUnknownError',
    });
    await assert.rejects(f.auth.passkeyLoginStart(), {
      name: 'SessionOutcomeUnknownError',
    });
    assert.equal(f.requests.length, 1);
  });
}

test('initial restore cannot fetch after a paused Web Lock resumes beyond the wall deadline', async (t) => {
  const waiting = deferred();
  const f = await fixture(t, {
    locks: { request: (_name, _options, callback) => waiting.promise.then(callback) },
  });
  const restore = f.auth.tryRestore();
  f.moveWallClock(10000);
  waiting.resolve();
  assert.equal(await restore, 'unavailable');
  assert.equal(f.requests.length, 0);
  assert.equal(f.timers.size, 0);
});

test('an initial rejected-refresh body completing after its wall deadline cannot start replay', async (t) => {
  const pending = deferred();
  const f = await fixture(t);
  f.enqueue({ ...response(null, 401), clone: () => ({ json: () => pending.promise }) });
  const restore = f.auth.tryRestore();
  await flush();
  f.moveWallClock(10000);
  pending.resolve({ error: 'Invalid token' });
  assert.equal(await restore, 'unavailable');
  assert.equal(f.requests.length, 1);
  assert.equal(f.timers.size, 0);
});

test('dismissing an idle authentication dialog does not cancel a valid startup restore', async (t) => {
  const pending = deferred();
  const f = await fixture(t);
  const { AuthDialogFlow } = await loadTypeScript('src/auth-dialog.ts');
  const flow = new AuthDialogFlow(() => f.auth.cancelPasskeyAttempt());
  f.enqueue(pending.promise);
  const restore = f.auth.tryRestore();
  assert.equal(flow.dismiss(), true);
  pending.resolve(response(session('restored')));
  assert.equal(await restore, 'restored');
  assert.equal(f.auth.userId, 'restored');
});

test('disposal preserves accepted identity without revoking or broadcasting the browser session', async (t) => {
  const f = await fixture(t);
  const mutations = [];
  f.auth.setSessionMutationHandler(() => mutations.push('changed'));
  await f.login('accepted');
  const token = f.auth.accessToken;
  const oldRefresh = [...f.timers.values()][0].callback;
  assert.deepEqual(mutations, ['changed']);
  f.auth.dispose();
  f.auth.dispose();
  assert.equal(f.timers.size, 0);
  assert.equal(f.auth.accessToken, token);
  assert.equal(f.auth.userId, 'accepted');
  assert.equal(f.auth.isLoggedIn, true);
  oldRefresh();
  await flush();
  assert.equal(f.requests.length, 1, 'disposing never sends logout or a queued refresh');
  assert.deepEqual(mutations, ['changed']);
  assert.deepEqual(f.changes, [[true, false]]);
});

test('disposal aborts a startup restore and refuses a late saved-session response', async (t) => {
  const f = await fixture(t);
  const pending = deferred();
  const states = [];
  f.auth.setOnRestoreStateChange((state) => states.push(state));
  f.enqueue(pending.promise);
  const restore = f.auth.tryRestore();
  await flush();
  const { signal } = f.requests[0].options;
  f.auth.dispose();
  assert.equal(signal.aborted, true);
  assert.equal(await restore, 'superseded');
  assert.equal(f.timers.size, 0);
  pending.resolve(response(session('late')));
  await flush();
  assert.equal(f.auth.userId, null);
  assert.deepEqual(states, ['checking'], 'retired callbacks receive no completion');
  assert.deepEqual(f.changes, []);
});

test('disposal aborts pending sign-in without adopting its late cookie response or restarting timers', async (t) => {
  const f = await fixture(t);
  await f.login('accepted');
  const token = f.auth.accessToken;
  const mutations = [];
  f.auth.setSessionMutationHandler(() => mutations.push('changed'));
  const pending = deferred();
  f.enqueue(pending.promise);
  const login = f.auth.login('replacement@example.test', 'password');
  const rejected = assert.rejects(login, superseded);
  await flush();
  const { signal } = f.requests[1].options;
  f.auth.dispose();
  assert.equal(signal.aborted, true);
  await rejected;
  pending.resolve(response(session('replacement')));
  await flush();
  assert.equal(f.auth.accessToken, token);
  assert.equal(f.auth.userId, 'accepted');
  assert.equal(f.timers.size, 0);
  assert.equal(f.requests.length, 2);
  assert.deepEqual(f.changes, [[true, false]]);
  assert.deepEqual(mutations, []);
});

for (const lateResult of ['response', 'failure']) {
  test(`disposal aborts scheduled refresh and its retention watchdog before a late ${lateResult}`, async (t) => {
    const f = await fixture(t);
    await f.login('accepted');
    const token = f.auth.accessToken;
    const pending = deferred();
    f.enqueue(pending.promise);
    await f.fire(REFRESH_MS);
    const { signal } = f.requests[1].options;
    const retiredTimers = [...f.timers.values()].map(({ callback }) => callback);
    assert.ok(retiredTimers.length > 0, 'the refresh owns a retention watchdog');
    f.auth.dispose();
    assert.equal(signal.aborted, true);
    assert.equal(f.timers.size, 0);
    if (lateResult === 'response') pending.resolve(response(session('replacement')));
    else pending.reject(new Error('retired network failure'));
    retiredTimers.forEach((callback) => callback());
    await flush();
    assert.equal(f.auth.accessToken, token);
    assert.equal(f.auth.userId, 'accepted');
    assert.equal(f.timers.size, 0, 'late completion cannot schedule a retry');
    assert.equal(f.requests.length, 2);
    assert.deepEqual(f.changes, [[true, false]]);
  });
}

test('authoritative cross-tab sign-out clears uncertainty and permits a fresh explicit sign-in', async (t) => {
  const f = await fixture(t);
  f.enqueue(response({ unexpected: 'malformed successful login' }));
  await assert.rejects(f.auth.login('fixture@example.test', 'password'), {
    name: 'SessionOutcomeUnknownError',
  });
  f.auth.invalidateSharedSession();
  f.enqueue(response({ error: 'No session' }, 401));
  await f.auth.reconcileSharedSession();
  assert.equal(f.auth.isLoggedIn, false);
  await f.login('fresh');
  assert.equal(f.auth.userId, 'fresh');
});
