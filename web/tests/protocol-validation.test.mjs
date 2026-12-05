import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import {
  validateAndNormalizeRtpCapabilities,
  validateAndNormalizeRtpParameters,
} from 'mediasoup-client/ortc';
import { loadContractModules } from './native-fixtures.mjs';

const { decodeServerMessage: decode } = (await loadContractModules())['./protocol-validation'];
const invalid = /Invalid server message/;
const ice = { usernameFragment: 'fixture', password: 'fixture-password', iceLite: true };
const candidate = {
  foundation: 'udp',
  priority: 1076302079,
  address: '127.0.0.1',
  protocol: 'udp',
  port: 40000,
  type: 'host',
};
const dtls = { role: 'auto', fingerprints: [{ algorithm: 'sha-256', value: 'AA:BB' }] };
const codec = {
  mimeType: 'audio/opus',
  payloadType: 111,
  clockRate: 48000,
  channels: 2,
  parameters: { useinbandfec: 1, 'sprop-stereo': '1' },
  rtcpFeedback: [{ type: 'transport-cc', parameter: '' }],
};
const extension = { uri: 'urn:ietf:params:rtp-hdrext:ssrc-audio-level', id: 10, encrypt: false };
const rtp = {
  mid: '0',
  codecs: [codec],
  headerExtensions: [extension],
  encodings: [
    {
      ssrc: 1234,
      rtx: { ssrc: 1235 },
      codecPayloadType: 111,
      dtx: false,
      scalabilityMode: 'L1T1',
      maxBitrate: 100000,
    },
  ],
  rtcp: { cname: 'fixture', reducedSize: true },
  msid: 'fixture-stream',
};
const { payloadType, ...codecCapability } = codec;
const capabilities = {
  codecs: [{ ...codecCapability, kind: 'audio', preferredPayloadType: payloadType }],
  headerExtensions: [
    {
      kind: 'audio',
      uri: extension.uri,
      preferredId: 10,
      preferredEncrypt: false,
      direction: 'sendrecv',
    },
  ],
};
const participant = {
  id: 'participant',
  name: 'Person',
  role: 'user',
  authenticated: true,
  producers: [{ id: 'producer', kind: 'audio', source: 'microphone' }],
  chatStyle: { color: 'rose', style: 'accent' },
};
const chat = {
  messageId: 'message',
  clientMessageId: 'draft',
  participantId: 'participant',
  participantName: 'Person',
  revision: 0,
  content: 'Hello',
  sentAt: '2026-09-11T00:00:00Z',
  chatStyle: { color: null, style: 'bubble' },
  replyTo: {
    messageId: 'earlier',
    participantId: 'other',
    participantName: 'Other',
    excerpt: 'Hi',
  },
  reactions: [{ emoji: '🎉', participantIds: ['participant'] }],
};
// A public broadcast carries the entry's own fields; reactions arrive by their own event.
const { reactions: _reactions, ...publicChat } = chat;

test('only the server’s explicit true marker identifies a durable account conversation', () => {
  const message = { ...chat, recipientId: 'recipient', accountConversation: true };
  const received = (entry) => decode({ type: 'privateMessageReceived', message: entry });
  assert.equal(received(message).message.accountConversation, true);
  for (const marker of [false, 'true', 1, {}]) {
    assert.throws(() => received({ ...message, accountConversation: marker }), invalid);
  }
  const guest = { ...message };
  delete guest.accountConversation;
  assert.equal(received(guest).message.accountConversation, undefined);
});

test('a server message must carry its confirmed chat appearance', () => {
  const bare = { ...chat };
  delete bare.chatStyle;
  assert.throws(() => decode({ type: 'chatReceived', ...bare }), invalid);
});
// Exactly what the server's RoomSettingsView writes for a default room named Room
// (src/room/settings.rs pins the same object): no owner, and no limit or topic key
// when none is set.
const settings = {
  nameStyle: { color: null, style: 'accent' },
  historyRetentionDays: 0,
  topicStyle: { color: null, style: 'accent' },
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
};
const snapshot = {
  participants: [participant],
  messages: [chat],
  chatSessionId: '7b1e9f3a-5c2d-4e8f-9a0b-1c2d3e4f5a6b',
  roomSettings: settings,
  yourRole: 'user',
  canReadSharedRoomAttachments: false,
  nickname: 'Person',
  textMuted: false,
  camBanned: false,
  canChat: true,
  canBroadcast: true,
  pausedProducerIds: [],
  localProducerIds: [],
  allowPrivateMessages: true,
  ignoredParticipantIds: [],
  lobby: [{ participantId: 'waiting', displayName: 'Guest', authenticated: false }],
};
const ban = {
  banId: 'ban',
  displayName: 'Person',
  reason: null,
  expiresAt: null,
  authenticated: true,
};
const member = {
  userId: 'user',
  displayName: 'Person',
  role: 'user',
  online: false,
  authenticated: true,
};
const report = {
  reportId: 'report',
  reporterId: 'reporter',
  reporterName: 'Reporter',
  targetParticipantId: 'target',
  targetName: 'Target',
  reason: 'Test report',
  status: 'open',
  createdAt: '2026-09-11T00:00:00Z',
  resolvedAt: null,
};
const event = {
  eventId: 'event',
  action: 'ban',
  actorId: 'owner',
  actorName: 'Owner',
  targetId: 'target',
  targetName: 'Target',
  targetAuthenticated: true,
  reason: 'Test ban',
  expiresAt: '2026-09-12T00:00:00Z',
  reportId: 'report',
  createdAt: '2026-09-11T00:00:00Z',
  targetIp: '203.0.113.7',
};
const socialData = {
  setChatPreferences: { allowPrivateMessages: true, ignoredParticipantIds: [] },
  changeNickname: { nickname: 'Person' },
  setChatStyle: { chatStyle: { color: 'violet', style: 'text' } },
  editChatMessage: { message: { ...chat, revision: 1, editedAt: '2026-10-08T00:00:00Z' } },
  getAttachmentAccess: { token: 'signed.fixture.token', expiresAt: '2026-10-09T12:05:00Z' },
  getPinnedMessages: { messages: [chat] },
  setPinnedMessage: { messages: [chat] },
  removeChatMessage: { messageId: 'message', removedAt: '2026-10-07T00:00:00Z' },
  reactToMessage: {
    messageId: 'message',
    reactions: [{ emoji: '🎉', participantIds: ['participant'] }],
  },
  getRoomSnapshot: snapshot,
  getChatHistory: {
    messages: [chat],
    nextCursor: null,
    readMessageId: null,
    newerCursor: null,
    firstUnreadMessageId: null,
    retentionDays: 7,
  },
  markChatRead: { readMessageId: 'message' },
  setRoomHistory: { retentionDays: 7 },
  listRoomBans: { bans: [ban], hasMore: false },
  removeRoomBan: { removed: true },
  listRoomMembers: { members: [member], hasMore: false },
  setMemberRole: { updated: true },
  reportParticipant: { reportId: 'report', status: 'open' },
  listRoomReports: { reports: [report], hasMore: false },
  resolveRoomReport: { reportId: 'report', status: 'resolved' },
  listModerationEvents: { events: [event], hasMore: false },
};
const fixtures = [
  { type: 'authenticationRenewed', requestId: 'renewal-1', expiresAt: 1800000000 },
  { type: 'authenticationRenewalFailed', requestId: 'renewal-1' },
  {
    type: 'authenticationRenewalDeferred',
    requestId: 'renewal-1',
    retryAfterMs: 3000,
    expiresAt: 1800000000,
  },
  {
    type: 'roomJoined',
    participantId: 'self',
    participants: [participant],
    reconnectToken: 'fixture-token',
    yourRole: 'guest',
    yourName: 'Self',
    yourChatStyle: { color: 'sky', style: 'text' },
    roomSettings: settings,
  },
  { type: 'error', code: 'request_failed', message: 'Test error' },
  { type: 'roomPasswordRequired' },
  { type: 'roomClosed', reason: 'Deleted' },
  { type: 'serverRestarting', reason: 'Server shutting down' },
  { type: 'routerRtpCapabilities', rtpCapabilities: capabilities },
  {
    type: 'transportCreated',
    transportId: 'transport',
    iceParameters: ice,
    iceCandidates: [candidate],
    dtlsParameters: dtls,
    iceServers: [{ urls: ['stun:example.test'], username: 'fixture', credential: 'fixture' }],
  },
  { type: 'transportConnected', transportId: 'transport' },
  { type: 'producerCreated', producerId: 'producer' },
  {
    type: 'consumerCreated',
    consumerId: 'consumer',
    producerId: 'producer',
    kind: 'audio',
    rtpParameters: rtp,
  },
  {
    type: 'participantJoined',
    participantId: 'participant',
    participantName: 'Person',
    role: 'guest',
    authenticated: false,
    chatStyle: { color: null, style: 'accent' },
  },
  { type: 'participantLeft', participantId: 'participant' },
  {
    type: 'newProducer',
    participantId: 'participant',
    producerId: 'producer',
    kind: 'video',
    source: 'camera',
  },
  ...['producerClosed', 'producerPaused', 'producerResumed'].map((type) => ({
    type,
    producerId: 'producer',
  })),
  ...['consumerResumed', 'consumerPaused'].map((type) => ({ type, consumerId: 'consumer' })),
  { type: 'mediaControlApplied', requestId: 'control-1' },
  { type: 'roomControlApplied', requestId: 'room-control-1' },
  { type: 'reconnectResult', success: false, participantId: '' },
  {
    type: 'iceRestarted',
    transportId: 'transport',
    iceParameters: ice,
    iceServers: [{ urls: ['turn:relay.example:3478'], username: '1:u', credential: 'c' }],
  },
  { type: 'connectionStats', availableBitrate: null },
  {
    type: 'consumerLayersChanged',
    consumerId: 'consumer',
    spatialLayer: null,
    temporalLayer: null,
  },
  { type: 'chatReceived', ...publicChat },
  { type: 'chatMessageEdited', message: { ...chat, revision: 1 } },
  { type: 'pinnedMessagesChanged', messages: [chat] },
  { type: 'chatMessageRemoved', messageId: 'message', removedAt: '2026-10-07T00:00:00Z' },
  {
    type: 'privateMessageReceived',
    message: { ...chat, recipientId: 'self', recipientName: 'Recipient' },
  },
  { type: 'messageAck', clientMessageId: 'draft', message: chat },
  {
    type: 'messageRetryResult',
    clientMessageId: 'draft',
    outcome: 'unknown',
    reason: 'receipt_expired',
  },
  { type: 'socialResponse', requestId: 'request', action: 'getRoomSnapshot', data: snapshot },
  {
    type: 'socialError',
    code: 'request_failed',
    requestId: 'request',
    clientMessageId: 'draft',
    message: 'Test error',
  },
  { type: 'nicknameChanged', participantId: 'participant', nickname: 'New name' },
  { type: 'participantTyping', participantId: 'participant', targetParticipantId: 'local' },
  {
    type: 'chatStyleChanged',
    participantId: 'participant',
    chatStyle: { color: 'teal', style: 'bubble' },
  },
  {
    type: 'messageReactions',
    messageId: 'message',
    reactions: [{ emoji: '👍', participantIds: ['participant', 'other'] }],
  },
  { type: 'activeSpeaker', participantId: 'participant' },
  { type: 'audioLevels', levels: [{ participantId: 'participant', volume: -127 }] },
  { type: 'forceClosedProducer', producerId: 'producer', reason: 'Closed' },
  ...['camBanned', 'camUnbanned', 'textMuted', 'textUnmuted'].map((type) => ({
    type,
    participantId: 'participant',
  })),
  ...['participantKicked', 'participantBanned'].map((type) => ({
    type,
    participantId: 'participant',
    reason: null,
  })),
  {
    type: 'roleChanged',
    participantId: 'participant',
    newRole: 'user',
    canReadSharedRoomAttachments: false,
    grantedBy: '3f9c2a71-8d4e-4b6a-9e15-2c7d0b8a4f63',
  },
  { type: 'voiceRequested', participantId: 'participant', displayName: 'Person' },
  { type: 'roomSettingsChanged', settings },
  { type: 'topicChanged', topic: '', changedBy: 'moderator' },
  { type: 'lobbyWaiting', roomName: 'Room', topic: null, participantCount: 1, moderatorCount: 1 },
  { type: 'lobbyStatus', participantCount: 1, moderatorCount: 0 },
  { type: 'lobbyJoin', participantId: 'participant', displayName: 'Guest', authenticated: false },
  { type: 'lobbyDenied', reason: null },
  { type: 'lobbyAdmitted' },
];

test('fixtures cover every ServerMessage discriminant and every SocialAction', async (t) => {
  const types = fixtures.map((value) => value.type);
  assert.equal(new Set(types).size, types.length, 'each discriminant has one canonical fixture');
  const directory = await mkdtemp(join(tmpdir(), 'simplestchat-protocol-coverage-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const fixture = join(directory, 'coverage.ts');
  const protocol = fileURLToPath(new URL('../src/protocol.ts', import.meta.url));
  await writeFile(
    fixture,
    `import type { ServerMessage, SocialAction } from ${JSON.stringify(protocol)};
    export const messages = ${JSON.stringify(Object.fromEntries(types.map((type) => [type, true])))} satisfies Record<ServerMessage['type'], true>;
    export const actions = ${JSON.stringify(Object.fromEntries(Object.keys(socialData).map((action) => [action, true])))} satisfies Record<SocialAction, true>;
  `,
  );
  const config = join(directory, 'tsconfig.json');
  await writeFile(
    config,
    JSON.stringify({
      extends: fileURLToPath(new URL('../tsconfig.app.json', import.meta.url)),
      compilerOptions: {
        types: [fileURLToPath(new URL('../node_modules/vite/client.d.ts', import.meta.url))],
        tsBuildInfoFile: join(directory, 'coverage.tsbuildinfo'),
      },
      files: [fixture],
      include: [],
    }),
  );
  const result = spawnSync(
    process.execPath,
    [
      fileURLToPath(new URL('../node_modules/typescript/bin/tsc', import.meta.url)),
      '--project',
      config,
      '--pretty',
      'false',
    ],
    { encoding: 'utf8', timeout: 30_000 },
  );
  assert.equal(result.error, undefined, result.stderr);
  assert.equal(result.signal, null, result.stderr);
  assert.equal(result.status, 0, result.stdout + result.stderr);
});

for (const fixture of fixtures) {
  test(`decodes valid Rust-shaped ${fixture.type} without mutating wire data`, () => {
    const before = structuredClone(fixture);
    const result = decode(fixture);
    assert.equal(result.type, fixture.type);
    assert.deepEqual(fixture, before);
    assert.notEqual(result, fixture);
    assert.deepEqual(decode(result), result, 'normalization is idempotent');
  });
}

test('request and error IDs survive decoding and reject malformed correlation tokens', () => {
  const responseTypes = new Set([
    'routerRtpCapabilities',
    'transportCreated',
    'transportConnected',
    'producerCreated',
    'consumerCreated',
    'consumerResumed',
    'consumerPaused',
    'producerPaused',
    'producerResumed',
    'iceRestarted',
    'reconnectResult',
    'error',
  ]);
  for (const fixture of fixtures.filter((message) => responseTypes.has(message.type))) {
    for (const requestId of ['request-1', 'A_0-z', 'x'.repeat(64)]) {
      const decoded = decode({ ...fixture, requestId });
      assert.equal(decoded.requestId, requestId);
      assert.deepEqual(decoded, { ...decode(fixture), requestId });
    }
    for (const requestId of [null, '', 'x'.repeat(65), 'unsafe\n', 'é', 1, {}, [], true]) {
      assert.throws(() => decode({ ...fixture, requestId }), invalid);
    }
    assert.equal(Object.hasOwn(decode(fixture), 'requestId'), false);
  }
});

test('media control acknowledgements require a bounded correlation ID', () => {
  for (const requestId of [undefined, null, '', 'x'.repeat(65), 1, 'unsafe\n']) {
    assert.throws(() => decode({ type: 'mediaControlApplied', requestId }), invalid);
  }
  assert.deepEqual(decode({ type: 'mediaControlApplied', requestId: 'control-1' }), {
    type: 'mediaControlApplied',
    requestId: 'control-1',
  });
});

test('chat retry results use bounded identity and finite reasons; session binding is a UUID', () => {
  const result = {
    type: 'messageRetryResult',
    clientMessageId: 'draft-1',
    outcome: 'unknown',
    reason: 'receipt_expired',
  };
  for (const clientMessageId of ['', 'x'.repeat(65), 'unsafe\n', 1, null]) {
    assert.throws(() => decode({ ...result, clientMessageId }), invalid);
  }
  for (const reason of ['missing', '', 1, null])
    assert.throws(() => decode({ ...result, reason }), invalid);
  assert.throws(() => decode({ ...result, outcome: 'sent' }), invalid);
  for (const chatSessionId of ['', 'not-a-session', 'x'.repeat(1000), 1]) {
    assert.throws(
      () =>
        decode({
          type: 'socialResponse',
          requestId: 'snapshot',
          action: 'getRoomSnapshot',
          data: { ...snapshot, chatSessionId },
        }),
      invalid,
    );
  }
  const chatSessionId = 'ea1ed7c7-e66a-43ec-bd9d-106731208902';
  const valid = decode({
    type: 'socialResponse',
    requestId: 'snapshot',
    action: 'getRoomSnapshot',
    data: { ...snapshot, chatSessionId },
  });
  assert.equal(valid.data.chatSessionId, chatSessionId);
});

test('the roleChanged decoder requires a UUID grantedBy', () => {
  const changed = fixtures.find((fixture) => fixture.type === 'roleChanged');
  assert.equal(decode(changed).grantedBy, changed.grantedBy);
  for (const grantedBy of [
    'moderator',
    '',
    changed.grantedBy.slice(0, -1),
    `${changed.grantedBy}0`,
    changed.grantedBy.toUpperCase(),
    42,
  ])
    assert.throws(() => decode({ ...changed, grantedBy }), invalid, JSON.stringify(grantedBy));
});

test('deferred authentication renewal requires bounded integer timing fields', () => {
  const deferred = fixtures.find((fixture) => fixture.type === 'authenticationRenewalDeferred');
  for (const retryAfterMs of [0, -1, 5001, 1.5, NaN, Infinity, '3000', null]) {
    assert.throws(() => decode({ ...deferred, retryAfterMs }), invalid);
  }
  for (const expiresAt of [
    -1,
    1.5,
    Number.MAX_SAFE_INTEGER + 1,
    NaN,
    Infinity,
    '1800000000',
    null,
  ]) {
    assert.throws(() => decode({ ...deferred, expiresAt }), invalid);
  }
  for (const retryAfterMs of [1, 3000, 5000]) {
    assert.equal(decode({ ...deferred, retryAfterMs }).retryAfterMs, retryAfterMs);
  }
});

test('social actions validate their own result contract, including report lifecycle status', () => {
  const response = (action, data) => ({
    type: 'socialResponse',
    requestId: 'request',
    action,
    data,
  });
  for (const [action, data] of [
    ['getRoomSnapshot', socialData.listRoomMembers],
    ['listRoomMembers', socialData.listRoomBans],
    ['listRoomReports', socialData.listRoomMembers],
    ['changeNickname', socialData.removeRoomBan],
    ['removeRoomBan', socialData.changeNickname],
    ['reportParticipant', { reportId: 'report', status: 'resolved' }],
    ['resolveRoomReport', { reportId: 'report', status: 'open' }],
  ])
    assert.throws(() => decode(response(action, data)), invalid);
  assert.equal(
    decode(response('reportParticipant', { reportId: 'report', status: 'open' })).data.status,
    'open',
  );
  for (const status of ['resolved', 'dismissed']) {
    assert.equal(
      decode(response('resolveRoomReport', { reportId: 'report', status })).data.status,
      status,
    );
  }
  // A report answered by a sanction carries the newest history entry; an owner's
  // history carries addresses and a moderator's does not.
  const outcome = { action: 'ban', createdAt: '2026-09-11T01:00:00Z' };
  const answered = decode(
    response('listRoomReports', {
      reports: [{ ...report, status: 'resolved', outcome }],
      hasMore: false,
    }),
  );
  assert.deepEqual(answered.data.reports[0].outcome, outcome);
  assert.throws(
    () =>
      decode(
        response('listRoomReports', {
          reports: [{ ...report, outcome: { action: 'ban' } }],
          hasMore: false,
        }),
      ),
    invalid,
  );
  const { targetIp: _address, ...moderatorsView } = event;
  const history = decode(
    response('listModerationEvents', { events: [moderatorsView], hasMore: true }),
  );
  assert.equal(Object.hasOwn(history.data.events[0], 'targetIp'), false);
  assert.equal(history.data.hasMore, true);
});

for (const [action, data] of Object.entries(socialData)) {
  test(`validates nested social data for ${action}`, () => {
    const value = { type: 'socialResponse', requestId: 'request', action, data };
    assert.equal(decode(value).action, action);
    assert.throws(() => decode({ ...value, data: [] }), invalid);
    assert.throws(() => decode({ ...value, data: {} }), invalid);
  });
}

test('room settings frames decode to exactly the view the server writes', () => {
  const limited = { ...settings, maxParticipants: 12, maxBroadcasters: 4, topic: 'Welcome' };
  const joined = fixtures.find((value) => value.type === 'roomJoined');
  for (const view of [settings, limited]) {
    assert.deepEqual(decode({ ...joined, roomSettings: view }).roomSettings, view);
    assert.deepEqual(decode({ type: 'roomSettingsChanged', settings: view }).settings, view);
    const restored = decode({
      type: 'socialResponse',
      requestId: 'request',
      action: 'getRoomSnapshot',
      data: { ...snapshot, roomSettings: view },
    });
    assert.deepEqual(restored.data.roomSettings, view);
  }
});

test('normalizes Rust null optionals without losing meaningful false, zero, or empty strings', () => {
  const room = decode({
    ...fixtures.find((value) => value.type === 'roomJoined'),
    roomSettings: {
      ...settings,
      maxParticipants: null,
      maxBroadcasters: null,
      topic: null,
      ownerId: 'owner',
    },
  });
  assert.equal(Object.hasOwn(room.roomSettings, 'maxParticipants'), false);
  assert.equal(Object.hasOwn(room.roomSettings, 'maxBroadcasters'), false);
  assert.equal(Object.hasOwn(room.roomSettings, 'topic'), false);
  assert.equal(Object.hasOwn(room.roomSettings, 'ownerId'), false, 'unknown fields are stripped');
  assert.deepEqual(decode({ type: 'connectionStats', availableBitrate: 0 }), {
    type: 'connectionStats',
    availableBitrate: 0,
  });
  assert.deepEqual(decode({ type: 'topicChanged', topic: '', changedBy: '' }), {
    type: 'topicChanged',
    topic: '',
    changedBy: '',
  });
  assert.deepEqual(decode({ type: 'reconnectResult', success: false, participantId: '' }), {
    type: 'reconnectResult',
    success: false,
    participantId: '',
  });
});

test('requires an explicit source matching the kind for announced and listed producers', () => {
  const event = fixtures.find((value) => value.type === 'newProducer');
  const joined = fixtures.find((value) => value.type === 'roomJoined');
  const decodeRoster = (metadata) =>
    decode({
      ...joined,
      participants: [{ ...participant, producers: [{ id: 'producer', ...metadata }] }],
    }).participants[0].producers[0];
  for (const [kind, sources] of [
    ['audio', ['microphone', 'screen-audio']],
    ['video', ['camera', 'screen']],
  ]) {
    for (const source of sources) {
      assert.equal(decode({ ...event, kind, source }).source, source);
      assert.equal(decodeRoster({ kind, source }).source, source);
    }
    const wrongKind = kind === 'audio' ? 'camera' : 'microphone';
    for (const source of [undefined, null, 'other', wrongKind]) {
      assert.throws(() => decode({ ...event, kind, source }), invalid);
      assert.throws(() => decodeRoster({ kind, source }), invalid);
    }
    assert.throws(() => decodeRoster({ kind }), invalid);
  }
});

test('requires the wire ICE address and derives the local client alias from it', () => {
  const transport = fixtures.find((value) => value.type === 'transportCreated');
  const decodeCandidate = (entry) =>
    decode({ ...transport, iceCandidates: [entry] }).iceCandidates[0];
  const { address, ...rest } = candidate;
  const expected = { ...candidate, ip: address };
  assert.deepEqual(decodeCandidate(candidate), expected);
  assert.deepEqual(decodeCandidate({ ...candidate, ip: 'other.invalid' }), expected);
  assert.throws(() => decodeCandidate({ ...rest, ip: address }), invalid);
  assert.throws(() => decodeCandidate(rest), invalid);
});

test('decoded media remains accepted by the installed client validators', () => {
  const caps = decode(
    fixtures.find((value) => value.type === 'routerRtpCapabilities'),
  ).rtpCapabilities;
  const parameters = decode(
    fixtures.find((value) => value.type === 'consumerCreated'),
  ).rtpParameters;
  assert.doesNotThrow(() => validateAndNormalizeRtpCapabilities(caps));
  assert.doesNotThrow(() => validateAndNormalizeRtpParameters(parameters));
  assert.equal(parameters.encodings[0].rtx.ssrc, 1235);
  assert.equal(caps.codecs[0].parameters.useinbandfec, 1);
});

test('video VP8/RTX parameters and an ad-hoc snapshot with null settings remain valid', () => {
  const codecs = [
    {
      mimeType: 'video/VP8',
      payloadType: 100,
      clockRate: 90000,
      parameters: {},
      rtcpFeedback: [{ type: 'nack', parameter: 'pli' }],
    },
    {
      mimeType: 'video/rtx',
      payloadType: 101,
      clockRate: 90000,
      parameters: { apt: 100 },
      rtcpFeedback: [],
    },
  ];
  const value = {
    type: 'consumerCreated',
    consumerId: 'consumer',
    producerId: 'producer',
    kind: 'video',
    rtpParameters: {
      codecs,
      encodings: [{ ssrc: 1234, rtx: { ssrc: 1235 }, scalabilityMode: 'L3T3' }],
      rtcp: { reducedSize: true },
    },
  };
  const result = decode(value);
  assert.deepEqual(result.rtpParameters.codecs, codecs);
  assert.doesNotThrow(() => validateAndNormalizeRtpParameters(result.rtpParameters));
  const restored = decode({
    type: 'socialResponse',
    requestId: 'request',
    action: 'getRoomSnapshot',
    data: { ...snapshot, roomSettings: null },
  });
  assert.equal(restored.data.roomSettings, null);
});

test('chat looks must use the shared palette and treatments', () => {
  for (const style of [
    undefined,
    {},
    'rose',
    { color: 'neon', style: 'text' },
    { color: null, style: 'glow' },
  ]) {
    assert.throws(
      () => decode({ type: 'chatStyleChanged', participantId: 'participant', chatStyle: style }),
      invalid,
    );
  }
  const saved = decode({
    type: 'socialResponse',
    requestId: 'request',
    action: 'setChatStyle',
    data: { chatStyle: { color: 'violet', style: 'text' } },
  });
  assert.deepEqual(saved.data, { chatStyle: { color: 'violet', style: 'text' } });
});

test('rejects missing or mistyped required top-level fields for every variant', () => {
  const optionals = {
    roomJoined: ['roomSettings'],
    transportCreated: ['iceServers'],
    reconnectResult: ['reconnectToken'],
    chatReceived: ['replyTo', 'removedAt'],
    socialError: ['requestId', 'clientMessageId'],
    participantKicked: ['reason'],
    participantBanned: ['reason'],
    lobbyWaiting: ['topic'],
    lobbyDenied: ['reason'],
    participantTyping: ['targetParticipantId'],
  };
  for (const fixture of fixtures) {
    for (const key of Object.keys(fixture)) {
      if (optionals[fixture.type]?.includes(key)) continue;
      const missing = { ...fixture };
      delete missing[key];
      assert.throws(() => decode(missing), invalid, `${fixture.type}.${key} is required`);
      assert.throws(
        () => decode({ ...fixture, [key]: Array.isArray(fixture[key]) ? {} : [] }),
        invalid,
        `${fixture.type}.${key} rejects the wrong container`,
      );
    }
  }
});

test('rejects malformed nested participants, settings, messages, media and social pages', () => {
  const cases = [
    ['roomJoined', ['participants', 0, 'name'], 42],
    ['roomJoined', ['participants', 0, 'producers', 0, 'kind'], 'data'],
    ['roomJoined', ['participants', 0, 'authenticated'], 'true'],
    ['roomJoined', ['roomSettings', 'allowChat'], 'false'],
    ['roomJoined', ['roomSettings', 'maxParticipants'], 1.5],
    ['transportCreated', ['iceParameters', 'password'], false],
    ['transportCreated', ['iceCandidates', 0, 'port'], 65536],
    ['transportCreated', ['iceCandidates', 0, 'protocol'], 'quic'],
    ['transportCreated', ['dtlsParameters', 'fingerprints', 0, 'algorithm'], 'unknown'],
    ['transportCreated', ['dtlsParameters', 'fingerprints', 0, 'value'], 123],
    ['transportCreated', ['iceServers', 0, 'urls'], 'stun:example.test'],
    ['consumerCreated', ['rtpParameters', 'codecs', 0, 'clockRate'], '48000'],
    ['consumerCreated', ['rtpParameters', 'codecs', 0, 'parameters', 'useinbandfec'], {}],
    ['consumerCreated', ['rtpParameters', 'codecs', 0, 'rtcpFeedback', 0, 'type'], null],
    ['consumerCreated', ['rtpParameters', 'encodings', 0, 'rtx', 'ssrc'], '1235'],
    ['consumerCreated', ['rtpParameters', 'headerExtensions', 0, 'uri'], 'unknown'],
    ['consumerCreated', ['rtpParameters', 'rtcp', 'reducedSize'], 'true'],
    ['routerRtpCapabilities', ['rtpCapabilities', 'codecs', 0, 'kind'], false],
    ['routerRtpCapabilities', ['rtpCapabilities', 'headerExtensions', 0, 'direction'], 'sideways'],
    ['privateMessageReceived', ['message', 'content'], {}],
    ['messageAck', ['message', 'sentAt'], 123],
    ['audioLevels', ['levels', 0, 'volume'], Number.NaN],
    ['socialResponse', ['data', 'messages', 0, 'content'], 123],
    ['socialResponse', ['data', 'participants', 0, 'producers'], false],
    ['socialResponse', ['data', 'lobby', 0, 'authenticated'], 'false'],
    ['socialResponse', ['data', 'canReadSharedRoomAttachments'], undefined],
    ['socialResponse', ['data', 'canReadSharedRoomAttachments'], 'false'],
  ];
  for (const [type, path, value] of cases) {
    const fixture = structuredClone(fixtures.find((entry) => entry.type === type));
    let target = fixture;
    for (const key of path.slice(0, -1)) target = target[key];
    target[path.at(-1)] = value;
    assert.throws(() => decode(fixture), invalid, `${type}.${path.join('.')}`);
  }
  for (const [action, data] of [
    ['listRoomBans', { bans: [{ ...ban, authenticated: 1 }], hasMore: false }],
    ['listRoomMembers', { members: [{ ...member, online: 'false' }], hasMore: false }],
    ['listRoomReports', { reports: [{ ...report, status: 'pending' }], hasMore: false }],
    [
      'listModerationEvents',
      { events: [{ ...event, targetAuthenticated: 'yes' }], hasMore: false },
    ],
    ['listModerationEvents', { events: [{ ...event, createdAt: null }], hasMore: false }],
    ['setChatPreferences', { allowPrivateMessages: true, ignoredParticipantIds: [1] }],
  ])
    assert.throws(
      () => decode({ type: 'socialResponse', requestId: 'request', action, data }),
      invalid,
    );
});

test('unknown messages and non-JSON primitive shapes produce fixed payload-free errors', () => {
  for (const value of [
    null,
    [],
    true,
    1,
    'payload-sentinel',
    {},
    { type: 'payload-sentinel' },
    { type: 'error', code: 'request_failed', message: { secret: 'payload-sentinel' } },
    { type: 'socialResponse', action: 'unknown', requestId: 'request', data: {} },
  ]) {
    assert.throws(
      () => decode(value),
      (error) => error.message === 'Invalid server message',
    );
  }
});
