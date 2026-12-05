import assert from 'node:assert/strict';
import test from 'node:test';
import { loadContractModules } from './native-fixtures.mjs';
import { uiFixture } from './ui-fixture.mjs';

const appearance = { color: null, style: 'accent' };
const profile = {
  id: 'account',
  display_name: 'Person',
  avatar_url: null,
  bio: '',
  profile_style: appearance,
};
const account = { ...profile, email: 'person@example.test', recovery_enabled: false };
const accountSession = {
  id: '11111111-1111-4111-8111-111111111111',
  current: true,
  created_at: '2026-10-07T10:00:00Z',
  refreshed_at: '2026-10-07T12:00:00Z',
  expires_at: '2026-10-14T12:00:00Z',
};
const room = {
  id: 'room',
  display_name: 'Room',
  topic: null,
  participant_count: 0,
  password_protected: false,
  moderated: false,
  broadcaster_count: 0,
  description: '',
  image_url: null,
  secret: false,
  name_style: appearance,
  topic_style: appearance,
};
// The server's RoomSettingsView for a default room: no owner, and no limit or topic
// key when none is set.
const settings = {
  id: 'room',
  displayName: 'Room',
  passwordProtected: false,
  requireRegistration: false,
  allowScreenSharing: true,
  allowChat: true,
  allowVideo: true,
  moderated: false,
  inviteOnly: false,
  secret: false,
  lobbyEnabled: false,
  pushToTalk: false,
  guestsAllowed: true,
  guestsCanBroadcast: true,
  nameStyle: appearance,
  historyRetentionDays: 0,
  topicStyle: appearance,
};
const invite = {
  id: '11111111-1111-4111-8111-111111111111',
  uses_left: 1,
  expires_at: '2026-10-05T00:00:00Z',
  created_at: '2026-09-28T00:00:00Z',
};
const roomInvite = { ...invite, role: 'member' };
const redemption = { room_id: 'room', display_name: 'Room', role: 'member' };
const preferences = {
  allowPrivateMessages: false,
  sounds: true,
  largeText: false,
  timestamps: 'seconds',
  ignored: [{ id: 'person', name: 'Person' }],
};

test('saved-room administration binds each action to its selected room and validates bounded pages', async () => {
  const { ui, state } = await uiFixture();
  const signal = new AbortController().signal;
  const requests = [
    ['administration', ['token', 'room /?', signal], 'GET', '', { role: 'owner', settings }],
    [
      'administrationSettings',
      ['token', 'room /?', { allowChat: false }, signal],
      'PATCH',
      '/settings',
      { role: 'owner', settings },
    ],
    [
      'administrationMembers',
      ['token', 'room /?', 100, signal],
      'GET',
      '/members?offset=100',
      { members: [], hasMore: false },
    ],
    [
      'administrationBans',
      ['token', 'room /?', 0, signal],
      'GET',
      '/bans?offset=0',
      { bans: [], hasMore: false },
    ],
    [
      'administrationReports',
      ['token', 'room /?', 0, signal],
      'GET',
      '/reports?offset=0',
      { reports: [], hasMore: false },
    ],
    [
      'administrationHistory',
      ['token', 'room /?', 0, signal],
      'GET',
      '/history?offset=0',
      { events: [], hasMore: false },
    ],
    [
      'administrationLobby',
      ['token', 'room /?', 0, signal],
      'GET',
      '/lobby?offset=0',
      { lobby: [], hasMore: false },
    ],
    [
      'administrationRole',
      ['token', 'room /?', 'person /?', 2, signal],
      'PUT',
      '/members/person%20%2F%3F',
      { updated: true },
    ],
    [
      'administrationUnban',
      ['token', 'room /?', 'ban /?', signal],
      'DELETE',
      '/bans/ban%20%2F%3F',
      { removed: true },
    ],
    [
      'administrationResolve',
      ['token', 'room /?', 'report /?', 'resolved', signal],
      'PUT',
      '/reports/report%20%2F%3F',
      { reportId: 'report /?', status: 'resolved' },
    ],
    [
      'administrationModerate',
      ['token', 'room /?', { action: 'kick', targetParticipantId: 'person' }, signal],
      'POST',
      '/moderation',
      { updated: true },
    ],
    [
      'administrationLobbyAction',
      ['token', 'room /?', 'person /?', 'deny', 'Full', signal],
      'POST',
      '/lobby/person%20%2F%3F',
      { updated: true },
    ],
    [
      'administrationSanction',
      [
        'token',
        'room /?',
        { targetParticipantId: 'person', kind: 'camera', enabled: true },
        signal,
      ],
      'POST',
      '/sanctions',
      { updated: true },
    ],
  ];
  for (const [method, args, verb, suffix, response] of requests) {
    state.response = {
      ok: true,
      status: 200,
      json: async () => ({ ...response, private: 'secret' }),
    };
    const decoded = await ui.api[method](...args);
    const [url, options] = state.requests.at(-1);
    assert.equal(url, `/api/rooms/room%20%2F%3F/administration${suffix}`);
    assert.equal(options.method, verb);
    assert.equal(options.headers.Authorization, 'Bearer token');
    assert.equal(Object.hasOwn(decoded, 'private'), false);
  }
  for (const body of [null, { role: 'user', settings }, { role: 'owner', settings: {} }]) {
    state.response.json = async () => body;
    await assert.rejects(ui.api.administration('token', 'room', signal), /invalid data/);
  }
  state.response.json = async () => ({
    members: Array(101).fill({
      userId: 'person',
      displayName: 'Person',
      role: 'user',
      online: true,
      authenticated: true,
    }),
    hasMore: false,
  });
  await assert.rejects(ui.api.administrationMembers('token', 'room', 0, signal), /invalid data/);
  state.response.json = async () => ({
    lobby: [
      { participantId: 'person', displayName: 'Person', authenticated: false, role: 'imposter' },
    ],
    hasMore: false,
  });
  await assert.rejects(ui.api.administrationLobby('token', 'room', 0, signal), /invalid data/);
});

test('private reactions set explicit presence so repeating an uncertain request does not invert intent', async () => {
  const { ui, state } = await uiFixture();
  const response = {
    messageId: 'message',
    reactions: [{ emoji: '👍', participantIds: ['account'] }],
  };
  state.response = { ok: true, status: 200, json: async () => response };
  for (let attempt = 0; attempt < 2; attempt++) {
    assert.deepEqual(
      await ui.api.setPrivateReaction(
        'token',
        'peer /?',
        'message /?',
        { emoji: '👍', present: true },
        new AbortController().signal,
      ),
      response,
    );
    const [url, options] = state.requests.at(-1);
    assert.equal(url, '/api/auth/inbox/peer%20%2F%3F/messages/message%20%2F%3F/reactions');
    assert.equal(options.method, 'PUT');
    assert.deepEqual(JSON.parse(options.body), { emoji: '👍', present: true });
  }
});
const endpoints = [
  [
    'public profile',
    (api) => api.publicProfile('user /?'),
    '/api/auth/profiles/user%20%2F%3F',
    'GET',
    profile,
  ],
  ['account profile', (api) => api.accountProfile('token'), '/api/auth/profile', 'GET', account],
  [
    'account sessions',
    (api) => api.accountSessions('token'),
    '/api/auth/sessions',
    'GET',
    [accountSession],
  ],
  [
    'profile update',
    (api) => api.updateProfile('token', profile),
    '/api/auth/profile',
    'PATCH',
    account,
  ],
  [
    'recovery key',
    (api) => api.recoveryKey('token', { current_password: 'fixture' }),
    '/api/auth/recovery/key',
    'POST',
    { recovery_key: 'saved-key' },
  ],
  [
    'public rooms',
    (api) => api.rooms(new URLSearchParams({ page: '1', q: 'test room' })),
    '/api/rooms?page=1&q=test+room',
    'GET',
    [room],
  ],
  ['owned rooms', (api) => api.ownRooms('token'), '/api/rooms/mine', 'GET', [room]],
  [
    'room creation',
    (api) => api.createRoom('token', { id: 'room', display_name: 'Room' }),
    '/api/rooms',
    'POST',
    settings,
  ],
  [
    'room identity',
    (api) => api.updateRoomIdentity('room /?', 'token', room),
    '/api/rooms/room%20%2F%3F/identity',
    'PATCH',
    room,
  ],
  [
    'chat preferences',
    (api) => api.accountPreferences('token'),
    '/api/auth/preferences',
    'GET',
    preferences,
  ],
  [
    'chat preferences update',
    (api) => api.updatePreferences('token', { timestamps: 'seconds' }),
    '/api/auth/preferences',
    'PATCH',
    preferences,
  ],
  [
    'registration invites',
    (api) => api.registrationInvites('token'),
    '/api/auth/invites',
    'GET',
    [invite],
  ],
  [
    'registration invite creation',
    (api) => api.createRegistrationInvite('token'),
    '/api/auth/invites',
    'POST',
    { ...invite, code: 'a'.repeat(32) },
  ],
  [
    'memberships',
    (api) => api.memberships('token'),
    '/api/rooms/memberships',
    'GET',
    { items: [{ ...room, role: 'member' }], next_cursor: null },
  ],
  [
    'room invites',
    (api) => api.roomInvites('token', 'room /?'),
    '/api/rooms/room%20%2F%3F/invites',
    'GET',
    [roomInvite],
  ],
  [
    'room invite creation',
    (api) => api.createRoomInvite('token', 'room', { role: 'member', uses: 1, days: 7 }),
    '/api/rooms/room/invites',
    'POST',
    { ...roomInvite, code: 'a'.repeat(32) },
  ],
  [
    'invite preview',
    (api) => api.previewInvite('token', 'a'.repeat(32)),
    '/api/rooms/invites/preview',
    'POST',
    redemption,
  ],
  [
    'invite redemption',
    (api) => api.redeemInvite('token', 'a'.repeat(32)),
    '/api/rooms/invites/redeem',
    'POST',
    redemption,
  ],
];

test('passkey management endpoints have fixed strict contracts and preserve cancellation signals', async () => {
  const { ui, state } = await uiFixture();
  const signal = new AbortController().signal;
  const summary = {
    password_enabled: false,
    recovery_enabled: true,
    passkeys: [{ id: '11111111-1111-4111-8111-111111111111', created_at: '2026-09-23T12:00:00Z' }],
    maximum: 10,
  };
  for (const [invoke, path, body] of [
    [() => ui.api.passkeySettings('token', signal), '/api/auth/passkeys', summary],
    [
      () => ui.api.passkeyAction('token', { operation: { action: 'add' } }, signal),
      '/api/auth/passkeys/start',
      {
        kind: 'authenticate',
        ceremony_id: 'owned',
        options: { publicKey: {}, mediation: 'required' },
      },
    ],
    [
      () => ui.api.passkeyAuthorize('token', { ceremony_id: 'owned', credential: {} }, signal),
      '/api/auth/passkeys/authorize',
      { kind: 'register', ceremony_id: 'owned-next', options: { publicKey: {} } },
    ],
    [
      () => ui.api.passkeyEnroll('token', { ceremony_id: 'owned', credential: {} }, signal),
      '/api/auth/passkeys/enroll',
      { kind: 'added' },
    ],
    [
      () =>
        ui.api.passkeyAction(
          'token',
          {
            operation: { action: 'replace', id: summary.passkeys[0].id },
          },
          signal,
        ),
      '/api/auth/passkeys/start',
      {
        kind: 'replace_registration',
        ceremony_id: 'owned-replacement',
        options: { publicKey: {} },
        recovery_key: 'sc-recovery-' + 'a'.repeat(43),
      },
    ],
    [
      () =>
        ui.api.passkeyEnroll('token', { ceremony_id: 'owned-replacement', credential: {} }, signal),
      '/api/auth/passkeys/enroll',
      { kind: 'replaced' },
    ],
  ]) {
    state.response = { ok: true, status: 200, json: async () => body };
    assert.deepEqual(await invoke(), body);
    assert.equal(state.requests.at(-1)[0], path);
    assert.ok(state.requests.at(-1)[1].signal instanceof AbortSignal);
    assert.equal(state.requests.at(-1)[1].signal.aborted, false);
    state.response.json = async () => ({ ...body, private: 'server secret' });
    await assert.rejects(
      invoke,
      path === '/api/auth/passkeys' ? /invalid data/ : ui.ApiOutcomeUnknownError,
    );
  }
  for (const invalid of [
    { ...summary, password_enabled: 'false' },
    { ...summary, maximum: 10000 },
    { ...summary, passkeys: [...summary.passkeys, ...summary.passkeys] },
    { ...summary, passkeys: [{ ...summary.passkeys[0], id: 'credential-private' }] },
    { ...summary, passkeys: [{ ...summary.passkeys[0], created_at: 'not a date' }] },
  ]) {
    state.response.json = async () => invalid;
    await assert.rejects(() => ui.api.passkeySettings('token', signal), /invalid data/);
  }
  for (const invalid of [
    { kind: 'login' },
    { kind: 'recovery_key', recovery_key: '' },
    { kind: 'authenticate', ceremony_id: '', options: { publicKey: {} } },
    { kind: 'replace_registration', ceremony_id: 'owned', options: { publicKey: {} } },
    {
      kind: 'replace_registration',
      ceremony_id: 'owned',
      options: { publicKey: {} },
      recovery_key: '',
    },
    {
      kind: 'replace_registration',
      ceremony_id: '',
      options: { publicKey: {} },
      recovery_key: 'saved',
    },
    { kind: 'replaced', recovery_key: 'must-not-leak' },
  ]) {
    state.response.json = async () => invalid;
    await assert.rejects(
      () => ui.api.passkeyAction('token', { operation: { action: 'add' } }, signal),
      ui.ApiOutcomeUnknownError,
    );
  }
});

for (const [name, request, path, method, valid] of endpoints) {
  test(`${name} uses its fixed endpoint decoder and never forwards unknown fields`, async () => {
    const { ui, state } = await uiFixture();
    const wire =
      name === 'account sessions'
        ? valid
        : Array.isArray(valid)
          ? valid.map((entry) => ({ ...entry, internal: 'private' }))
          : { ...valid, internal: 'private' };
    const before = structuredClone(wire);
    state.response = { ok: true, status: 200, json: async () => wire };
    const value = await request(ui.api);
    assert.equal(state.requests[0][0], path);
    assert.equal(state.requests[0][1].method, method);
    // Public reads carry neither the cookie nor a bearer; everything else sends both.
    const anonymous = name === 'public profile' || name === 'public rooms';
    assert.equal(state.requests[0][1].credentials, anonymous ? 'omit' : 'same-origin');
    assert.equal(
      state.requests[0][1].headers.Authorization,
      anonymous ? undefined : 'Bearer token',
    );
    assert.deepEqual(wire, before, 'decoding must not mutate a response object');
    for (const item of Array.isArray(value) ? value : [value]) {
      assert.equal(Object.hasOwn(item, 'internal'), false);
    }
    assert.deepEqual(value, valid);
  });

  test(`${name} rejects incomplete, mistyped, malformed and empty JSON without leaking its contents`, async () => {
    const { ui, state } = await uiFixture();
    for (const payload of [
      null,
      false,
      'private server fragment',
      { internal: 'private' },
      Array.isArray(valid) ? [{}] : [],
    ]) {
      state.response = { ok: true, status: 200, json: async () => payload };
      await assert.rejects(request(ui.api), {
        message:
          method === 'GET'
            ? 'The server returned invalid data. Please try again.'
            : new ui.ApiOutcomeUnknownError().message,
      });
    }
    state.response = {
      ok: true,
      status: 200,
      json: async () => {
        throw new SyntaxError('private parser fragment');
      },
    };
    await assert.rejects(request(ui.api), {
      message:
        method === 'GET'
          ? 'The server returned invalid data. Please try again.'
          : new ui.ApiOutcomeUnknownError().message,
    });
    state.response = {
      ok: true,
      status: 204,
      json: async () => {
        throw new Error('JSON must not be read');
      },
    };
    await assert.rejects(request(ui.api), {
      message:
        method === 'GET'
          ? 'The server returned invalid data. Please try again.'
          : new ui.ApiOutcomeUnknownError().message,
    });
  });
}

test('room creation drops an ownerId the response carries', async () => {
  const { ui, state } = await uiFixture();
  state.response = {
    ok: true,
    status: 200,
    json: async () => ({ ...settings, ownerId: 'account' }),
  };
  const created = await ui.api.createRoom('token', { id: 'room', display_name: 'Room' });
  assert.equal(Object.hasOwn(created, 'ownerId'), false, 'a room owner never reaches the client');
  assert.deepEqual(created, settings);
});

test('chat preferences refuse a timestamp format the contract does not list', async () => {
  const { ui, state } = await uiFixture();
  state.response = {
    ok: true,
    status: 200,
    json: async () => ({ ...preferences, timestamps: 'relative' }),
  };
  await assert.rejects(ui.api.accountPreferences('token'), /invalid data/);
});

test('directory counts are nullable when a room was busy at listing time', async () => {
  const { ui, state } = await uiFixture();
  state.response = {
    ok: true,
    status: 200,
    json: async () => [{ ...room, participant_count: null, broadcaster_count: null }],
  };
  const [listed] = await ui.api.ownRooms(null);
  assert.equal(listed.participant_count, null);
  assert.equal(listed.broadcaster_count, null);
});

test('session listings reject secret fields, duplicate handles and invalid current-session markers', async () => {
  const { ui, state } = await uiFixture();
  for (const invalid of [
    [],
    [accountSession, accountSession],
    [{ ...accountSession, current: false }],
    [{ ...accountSession, refresh_token_hash: 'private-hash' }],
    [{ ...accountSession, created_at: 'not a timestamp' }],
    [{ ...accountSession, id: 'not a uuid' }],
    Array.from({ length: 33 }, (_, index) => ({
      ...accountSession,
      id: `11111111-1111-4111-8111-${String(index).padStart(12, '0')}`,
      current: index === 0,
    })),
  ]) {
    state.response = { ok: true, status: 200, json: async () => invalid };
    await assert.rejects(ui.api.accountSessions('token'), /invalid data/);
  }
});

test("sign-in responses state the token's expiry and keep the token opaque", async () => {
  const { decodeAuthResponse } = (await loadContractModules())['./api-validation'];
  // The shape and timestamp the Rust serialization test pins.
  const signedIn = {
    token: 'A'.repeat(43),
    session_id: '2b388336-e451-480b-9086-8a474ad02676',
    expires_at: '2027-01-15T08:15:00.250Z',
    user: { id: 'account', email: 'person@example.test', display_name: 'Person' },
  };
  assert.deepEqual(decodeAuthResponse(signedIn), signedIn);
  assert.deepEqual(decodeAuthResponse({ ...signedIn, token: 'not.a.structured.token' }), {
    ...signedIn,
    token: 'not.a.structured.token',
  });
  for (const invalid of [
    { token: signedIn.token, user: signedIn.user },
    { ...signedIn, session_id: undefined },
    { ...signedIn, session_id: 'invalid' },
    { ...signedIn, expires_at: 'not a timestamp' },
    { ...signedIn, expires_at: 1800000900 },
    { ...signedIn, token: '' },
    { ...signedIn, token: 'A'.repeat(129) },
    { ...signedIn, user: { id: 'account' } },
  ])
    assert.throws(() => decodeAuthResponse(invalid), /Invalid response data/);
});

test('session revocations use fixed DELETE routes, preserve cancellation and require confirmed no-content responses', async () => {
  const { ui, state } = await uiFixture();
  const controller = new AbortController();
  state.response = {
    ok: true,
    status: 204,
    json: async () => {
      throw new Error('Must not parse');
    },
  };
  await ui.api.revokeSession('token', 'session /?', controller.signal);
  await ui.api.revokeOtherSessions('token', controller.signal);
  assert.deepEqual(
    state.requests.map(([path, options]) => [path, options.method]),
    [
      ['/api/auth/sessions/session%20%2F%3F', 'DELETE'],
      ['/api/auth/sessions/others', 'DELETE'],
    ],
  );
  state.response = { ok: true, status: 200, json: async () => ({}) };
  await assert.rejects(ui.api.revokeOtherSessions('token'), ui.ApiOutcomeUnknownError);
});

test('all serialized profile and directory fields remain required, including nullable values', async () => {
  const { ui, state } = await uiFixture();
  for (const [request, valid] of [
    [() => ui.api.accountProfile(null), account],
    [() => ui.api.publicProfile('account', null), profile],
    [() => ui.api.ownRooms(null), room],
  ]) {
    for (const key of Object.keys(valid)) {
      const incomplete = { ...valid };
      delete incomplete[key];
      state.response = {
        ok: true,
        status: 200,
        json: async () => (valid === room ? [incomplete] : incomplete),
      };
      await assert.rejects(request(), /server returned invalid data/, `${key} is required`);
    }
  }
  for (const patch of [
    { participant_count: -1 },
    { participant_count: 1.5 },
    { participant_count: Number.MAX_SAFE_INTEGER + 1 },
    { broadcaster_count: NaN },
    { description: null },
    { image_url: {} },
    { secret: 0 },
    { name_style: { color: '#fff', style: 'text' } },
    { topic_style: { color: 'green', style: 'script' } },
    { name_style: undefined },
  ]) {
    state.response = { ok: true, status: 200, json: async () => [{ ...room, ...patch }] };
    await assert.rejects(ui.api.ownRooms(null), /server returned invalid data/);
  }
  for (const patch of [
    { avatar_url: false },
    { recovery_enabled: 'false' },
    { bio: null },
    { email: 42 },
    { profile_style: { color: 'url(javascript:alert(1))', style: 'accent' } },
    { profile_style: { color: 'rose', style: 'unknown' } },
    { profile_style: undefined },
  ]) {
    state.response = { ok: true, status: 200, json: async () => ({ ...account, ...patch }) };
    await assert.rejects(ui.api.accountProfile(null), /server returned invalid data/);
  }
});

test('profile avatars decode only as null or a same-origin digest path, never image bytes', async () => {
  const { ui, state } = await uiFixture();
  const avatar =
    '/api/auth/profiles/0f8fad5b-d9cb-469f-a165-70867728950e/avatar?v=0123456789abcdef';
  for (const [request, valid] of [
    [() => ui.api.accountProfile(null), account],
    [() => ui.api.publicProfile('account', null), profile],
  ]) {
    for (const avatar_url of [null, avatar]) {
      state.response = { ok: true, status: 200, json: async () => ({ ...valid, avatar_url }) };
      assert.equal((await request()).avatar_url, avatar_url);
    }
    for (const avatar_url of [
      'data:image/jpeg;base64,YQ==',
      'https://example.test/avatar.png',
      `https://example.test${avatar}`,
      avatar.replace('?v=0123456789abcdef', '?v=0123456789ABCDEF'),
      avatar.replace('?v=0123456789abcdef', ''),
      `${avatar}&x=1`,
      '/api/rooms/lobby/image?v=0123456789abcdef',
      '/api/auth/profiles/account/avatar?v=0123456789abcdef',
    ]) {
      state.response = { ok: true, status: 200, json: async () => ({ ...valid, avatar_url }) };
      await assert.rejects(request(), /server returned invalid data/, avatar_url);
    }
  }
});

test('only password, recovery redemption and deletion accept 204 and never parse its body', async () => {
  const { ui, state } = await uiFixture();
  const calls = [
    () => ui.api.changePassword('token', { current_password: 'old', new_password: 'new' }),
    () =>
      ui.api.redeemRecovery({
        email: 'person@example.test',
        recovery_key: 'key',
        new_password: 'new',
      }),
    () => ui.api.deleteRoom('room /?', 'token'),
  ];
  let parses = 0;
  state.response = {
    ok: true,
    status: 204,
    json: async () => {
      parses++;
      throw new Error('No body');
    },
  };
  for (const call of calls) assert.equal(await call(), undefined);
  assert.equal(parses, 0);
  assert.deepEqual(
    state.requests.map(([path, options]) => [path, options.method]),
    [
      ['/api/auth/password', 'POST'],
      ['/api/auth/recovery/redeem', 'POST'],
      ['/api/rooms/room%20%2F%3F', 'DELETE'],
    ],
  );
  assert.equal(Object.hasOwn(state.requests[1][1].headers, 'Authorization'), false);
  assert.equal(Object.hasOwn(state.requests[2][1], 'body'), false);
  state.response = { ok: true, status: 200, json: async () => ({ accepted: true }) };
  for (const call of calls) await assert.rejects(call(), ui.ApiOutcomeUnknownError);
});

test('non-string JSON errors retain bounded plain text and network failures keep their identity', async () => {
  const { ui, state } = await uiFixture();
  for (const raw of ['{"error":null}', '{"error":{"detail":"bad"}}', '{"error":42}']) {
    state.response = { ok: false, status: 429, text: async () => raw };
    await assert.rejects(
      ui.api.ownRooms(null),
      (error) => error instanceof ui.ApiError && error.status === 429 && error.message === raw,
    );
  }
  const failure = new Error('Disconnected');
  const network = await uiFixture({
    fetch: async () => {
      throw failure;
    },
  });
  await assert.rejects(network.ui.api.ownRooms(null), (error) => error === failure);
});

test('capabilities and membership pagination own fixed decoded contracts', async () => {
  const { ui, state } = await uiFixture();
  const capabilities = {
    version: 1,
    accounts: true,
    passwordLogin: true,
    passkeyLogin: false,
    passwordRegistration: 'invite',
    passkeyRegistration: 'disabled',
    roomDirectory: true,
    roomCreation: true,
    adHocRooms: false,
  };
  state.response = {
    ok: true,
    status: 200,
    json: async () => ({ ...capabilities, private: 'removed' }),
  };
  assert.deepEqual(await ui.api.capabilities(), capabilities);
  assert.equal(state.requests[0][0], '/api/capabilities');
  assert.equal(state.requests[0][1].credentials, 'omit');
  for (const wrong of [
    { ...capabilities, version: 2 },
    { ...capabilities, passwordRegistration: 'maybe' },
  ]) {
    state.response = { ok: true, status: 200, json: async () => wrong };
    await assert.rejects(ui.api.capabilities(), /invalid data/);
  }
  state.response = { ok: true, status: 200, json: async () => ({ items: [], next_cursor: null }) };
  assert.deepEqual(await ui.api.memberships('token', 'after /?'), { items: [], next_cursor: null });
  assert.equal(state.requests.at(-1)[0], '/api/rooms/memberships?after=after%20%2F%3F');
  const page = {
    items: [{ ...room, role: 'member' }],
    next_cursor: 'next-room',
  };
  state.response = { ok: true, status: 200, json: async () => page };
  assert.deepEqual(await ui.api.memberships('token'), page);
  assert.equal(state.requests.at(-1)[0], '/api/rooms/memberships');
  for (const invalid of [
    [],
    page.items,
    { ...page, next_cursor: 4 },
    { items: [{ ...room, role: 4 }], next_cursor: null },
    { items: [] },
  ]) {
    state.response = { ok: true, status: 200, json: async () => invalid };
    await assert.rejects(ui.api.memberships('token'), /invalid data/);
  }
});

test('invitation secrets travel only in JSON bodies; revocation uses nonsecret IDs', async () => {
  const { ui, state } = await uiFixture();
  const code = 'a'.repeat(32);
  state.response = { ok: true, status: 200, json: async () => redemption };
  for (const action of ['previewInvite', 'redeemInvite']) {
    await ui.api[action]('token', code);
    const [path, init] = state.requests.at(-1);
    assert.equal(path.includes(code), false);
    assert.deepEqual(JSON.parse(init.body), { code });
  }
  state.response = { ok: true, status: 204 };
  await ui.api.revokeRoomInvite('token', 'room', invite.id);
  assert.equal(state.requests.at(-1)[0], `/api/rooms/room/invites/${invite.id}`);
  await ui.api.revokeRegistrationInvite('token', invite.id);
  assert.equal(state.requests.at(-1)[0], `/api/auth/invites/${invite.id}`);
});

test('WebSocket ticket minting validates its short-lived credential and preserves cancellation', async () => {
  const { ui, state } = await uiFixture();
  const controller = new AbortController();
  const valid = { ticket: 'a'.repeat(43), expires_in: 30 };
  state.response = { ok: true, status: 200, json: async () => valid };
  assert.deepEqual(await ui.api.websocketTicket('private-token', controller.signal), valid);
  const [path, init] = state.requests[0];
  assert.equal(path, '/api/auth/ws-ticket');
  assert.equal(init.method, 'POST');
  assert.equal(init.headers.Authorization, 'Bearer private-token');
  assert.deepEqual(JSON.parse(init.body), {});
  for (const value of [
    { ...valid, ticket: 'a'.repeat(42) },
    { ...valid, ticket: 'a'.repeat(44) },
    { ...valid, ticket: '/'.repeat(43) },
    { ...valid, expires_in: 0 },
    { ...valid, expires_in: 31 },
    { ...valid, expires_in: 1.5 },
    { ...valid, expires_in: '30' },
  ]) {
    state.response.json = async () => value;
    await assert.rejects(
      ui.api.websocketTicket('private-token', controller.signal),
      ui.ApiOutcomeUnknownError,
    );
  }
  controller.abort();
  const before = state.requests.length;
  await assert.rejects(ui.api.websocketTicket('private-token', controller.signal));
  assert.equal(state.requests.length, before);
});
