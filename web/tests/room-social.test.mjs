import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import test from 'node:test';
import { loadTypeScript } from './native-fixtures.mjs';

const automaticStyle = { color: null, style: 'accent' };

function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
async function flush() {
  // Native dynamic imports settle through the event loop, beyond promise jobs.
  await new Promise((resolve) => setImmediate(resolve));
  for (let i = 0; i < 12; i++) await Promise.resolve();
}

async function harness(options = {}) {
  const sent = [],
    instances = [],
    social = [],
    tracks = [],
    removed = [],
    recovery = [];
  const records = {
    admissions: 0,
    localChanges: 0,
    departures: [],
    departureNames: [],
    retries: 0,
  };
  const timers = new Map();
  let timerId = 0;
  class Media {
    tracks = new Map();
    closedConsumers = [];
    closes = 0;
    audioEnabled = false;
    videoEnabled = false;
    isScreenSharing = false;
    reconciled = [];
    suspensions = 0;
    resumptions = 0;
    replacements = 0;
    constructor() {
      instances.push(this);
    }
    async setup() {
      await options.setup?.(this);
    }
    suspendSignaling() {
      this.suspensions++;
    }
    resumeSignaling() {
      this.resumptions++;
    }
    async replaceReceiveTransport() {
      this.replacements++;
      this.tracks.clear();
      await options.replaceReceive?.(this);
    }
    async consume(id) {
      const track = await (options.consume?.(id, this) ?? { id });
      this.tracks.set(id, track);
      return track;
    }
    close() {
      this.closes++;
      this.tracks.clear();
    }
    closeConsumerByProducer(id) {
      this.closedConsumers.push(id);
      this.tracks.delete(id);
    }
    getConsumerTrackByProducer(id) {
      return this.tracks.get(id) ?? null;
    }
    closeLocalProducer() {
      return false;
    }
    reconcileLocalProducers(ids) {
      this.reconciled.push(ids);
      return options.reconcileChanged ?? false;
    }
    setConsumerHiddenByProducer() {}
    setConsumerQualityByProducer() {
      return true;
    }
    setConsumerSizeCapByProducer() {
      return true;
    }
    setCapturePreferences() {}
  }
  const signaling = {
    connected: true,
    setOnMessage(handler) {
      this.onMessage = handler;
    },
    setOnReconnected(handler) {
      this.onReconnected = handler;
    },
    setOnReconnectFailed(handler) {
      this.onReconnectFailed = handler;
    },
    setOnConnectionLost(handler) {
      this.onConnectionLost = handler;
    },
    completeRestartRecovery() {},
    retryConnection() {
      records.retries++;
    },
    send(message) {
      sent.push(message);
      if (options.sendError?.(message)) throw new Error('Send failed');
      if (message.type === 'joinRoom' && options.autoJoin !== false) {
        const reply = options.joinReply?.(message) ?? {
          type: 'roomJoined',
          participantId: 'local',
          participants: [],
          yourRole: options.role ?? 'user',
          reconnectToken: 'reconnect-token',
          roomSettings: options.settings && {
            nameStyle: automaticStyle,
            historyRetentionDays: 0,
            topicStyle: automaticStyle,
            ...options.settings,
          },
        };
        queueMicrotask(() => this.onMessage(reply));
      }
    },
    async request(message) {
      sent.push(message);
      return await (options.reconnect?.(message) ?? {
        type: 'reconnectResult',
        success: true,
        participantId: 'local',
        reconnectToken: 'rotated-token',
      });
    },
  };
  const events = {
    onParticipantsChanged() {},
    onLocalMediaChanged() {
      records.localChanges++;
    },
    onRemoteTrack(...args) {
      tracks.push(args);
    },
    onRemoteTrackRemoved(...args) {
      removed.push(args);
    },
    onParticipantLeft(id, name) {
      records.departures.push(id);
      if (name !== undefined) records.departureNames.push({ id, name });
    },
    onParticipantJoined() {},
    onConnectionStats() {},
    onActiveSpeaker() {},
    onAudioLevels() {},
    onModeration() {},
    onRoleChanged() {},
    onRoomSettingsChanged() {},
    onTopicChanged() {},
    onVoiceRequested() {},
    onLobbyWaiting() {},
    onLobbyJoin() {},
    onLobbyAdmitted() {},
    onLobbyDenied() {},
    onAdmissionComplete() {
      records.admissions++;
    },
    onSocialEvent(message) {
      social.push(message);
    },
    onRecoveryState(...args) {
      recovery.push(args);
    },
    ...(options.events ?? {}),
  };
  const globals = { crypto: { randomUUID } };
  if (options.fakeTimers) {
    globals.setTimeout = (fn) => {
      const id = ++timerId;
      timers.set(id, fn);
      return id;
    };
    globals.clearTimeout = (id) => {
      timers.delete(id);
    };
  }
  const { RoomClient } = await loadTypeScript('src/room/client.ts', {
    modules: {
      '../receive-policy': await loadTypeScript('src/receive-policy.ts'),
      '../media': { MediaManager: Media },
    },
    globals,
  });
  const room = new RoomClient(signaling, events);
  const reply = (message) => signaling.onMessage(message);
  const respond = (request, data) =>
    reply({ type: 'socialResponse', requestId: request.requestId, action: request.type, data });
  return {
    room,
    signaling,
    sent,
    instances,
    social,
    tracks,
    removed,
    recovery,
    records,
    timers,
    reply,
    respond,
  };
}

for (const boundary of ['membership', 'connection']) {
  test(`room control completion cannot own another ${boundary}'s pending action`, async () => {
    const first = deferred();
    const second = deferred();
    let requests = 0;
    const f = await harness({
      reconnect: () => (++requests === 1 ? first.promise : second.promise),
    });
    await f.room.join('room', 'Local');
    const old = f.room.updateRoomSettings({ chatEnabled: false });
    const oldRejected = assert.rejects(old, /session changed/);
    if (boundary === 'membership') {
      await f.room.leave();
      await f.room.join('another-room', 'Local');
    } else {
      f.signaling.connected = false;
      f.signaling.onConnectionLost();
      f.signaling.connected = true;
    }
    const current = f.room.updateRoomSettings({ chatEnabled: true });
    assert.equal(requests, 2, 'a stale action must not block the current owner');
    first.resolve({ type: 'roomControlApplied' });
    await oldRejected;
    await assert.rejects(
      f.room.updateRoomSettings({ chatEnabled: false }),
      /still awaiting confirmation/,
    );
    assert.equal(requests, 2, 'old cleanup must preserve the new pending token');
    second.resolve({ type: 'roomControlApplied' });
    await current;
    await f.room.leave();
  });
}

function snapshot(overrides = {}) {
  return {
    participants: [],
    messages: [],
    yourRole: 'user',
    canReadSharedRoomAttachments: false,
    roomSettings: null,
    nickname: 'Local',
    allowPrivateMessages: true,
    ignoredParticipantIds: [],
    textMuted: false,
    camBanned: false,
    canChat: true,
    canBroadcast: true,
    pausedProducerIds: [],
    localProducerIds: [],
    ...overrides,
  };
}

test('call outcomes wait for settled admission and include only expected selected remote producers', async () => {
  const setup = deferred();
  const signals = [];
  const h = await harness({
    setup: () => setup.promise,
    joinReply: () => ({
      type: 'roomJoined',
      participantId: 'local',
      reconnectToken: 'token',
      participants: [
        {
          id: 'remote',
          name: 'Remote',
          role: 'user',
          producers: [{ id: 'audio', kind: 'audio', source: 'microphone' }],
        },
      ],
    }),
    events: { onCallSignal: (signal) => signals.push(signal) },
  });
  const join = h.room.join('room', 'Local');
  await flush();
  assert.deepEqual(h.room.telemetryCallState(), {
    settled: false,
    rosterKnown: true,
    expected: 1,
    selected: 1,
    unavailable: false,
  });
  assert.deepEqual(signals, [{ type: 'start', kind: 'join' }]);
  setup.resolve();
  await join;
  assert.equal(h.room.telemetryCallState().settled, true);
  assert.deepEqual(signals.at(-1), { type: 'ready' });
  h.room.setRemoteMediaHidden('remote', true);
  assert.equal(h.room.telemetryCallState().selected, 0);
  assert.equal(h.room.telemetryCallState().expected, 1);
  h.reply({ type: 'producerPaused', producerId: 'audio' });
  assert.equal(h.room.telemetryCallState().expected, 0);
  await h.room.leave();
  assert.deepEqual(signals.at(-1), { type: 'superseded' });
  assert.equal(h.room.telemetryCallState().rosterKnown, false);
});

test('reconnect observation begins at socket loss and empty stale roster is never authoritative', async () => {
  const signals = [];
  const h = await harness({ events: { onCallSignal: (signal) => signals.push(signal) } });
  await h.room.join('room', 'Local');
  h.signaling.onConnectionLost();
  assert.deepEqual(signals.at(-1), { type: 'start', kind: 'reconnect' });
  assert.equal(h.room.telemetryCallState().rosterKnown, false);
  h.signaling.onReconnected();
  await flush();
  assert.equal(signals.filter((signal) => signal.kind === 'reconnect').length, 1);
  h.respond(h.sent.at(-1), snapshot());
  await flush();
  assert.deepEqual(h.room.telemetryCallState(), {
    settled: true,
    rosterKnown: true,
    expected: 0,
    selected: 0,
    unavailable: false,
  });
  await h.room.leave();
});

test('failed subscription evidence is retired with the producer and telemetry cannot interrupt membership', async () => {
  const h = await harness({
    consume: () => {
      throw new Error('Subscription unavailable');
    },
    events: {
      onCallSignal: () => {
        throw new Error('Broken reporter');
      },
    },
  });
  await h.room.join('room', 'Local');
  h.reply({
    type: 'participantJoined',
    participantId: 'remote',
    participantName: 'Remote',
    role: 'user',
  });
  h.reply({
    type: 'newProducer',
    participantId: 'remote',
    producerId: 'video',
    kind: 'video',
    source: 'camera',
  });
  await flush();
  assert.equal(h.room.telemetryCallState().unavailable, true);
  h.reply({ type: 'producerClosed', producerId: 'video' });
  assert.equal(h.room.telemetryCallState().unavailable, false);
  assert.equal(h.room.failedConsumes.size, 0);
  await h.room.leave();
});

for (const departure of ['event', 'snapshot', 'leave']) {
  test(`tile-size limits are bounded by current participants after ${departure}`, async () => {
    const h = await harness();
    await h.room.join('room', 'Local');
    for (let index = 0; index < 20; index++) {
      const participantId = `remote-${index}`;
      h.reply({
        type: 'participantJoined',
        participantId,
        participantName: 'Remote',
        role: 'user',
        authenticated: false,
      });
      h.room.setRemoteVideoSizeCap(participantId, 0);
    }
    assert.equal(h.room.videoSizeCaps.size, 20);
    if (departure === 'event') {
      for (let index = 0; index < 20; index++)
        h.reply({ type: 'participantLeft', participantId: `remote-${index}` });
    } else if (departure === 'snapshot') {
      const refresh = h.room.requestSocial('getRoomSnapshot');
      h.respond(h.sent.at(-1), snapshot());
      await refresh;
    } else {
      await h.room.leave();
    }
    assert.equal(h.room.videoSizeCaps.size, 0, 'departed participants must release size limits');
    // ResizeObserver callbacks may already be queued when a tile is detached.
    h.room.setRemoteVideoSizeCap('remote-0', 1);
    assert.equal(h.room.videoSizeCaps.size, 0, 'a late resize must not restore retired state');
    await h.room.leave();
  });
}

test('room closure releases media and pending actions and cannot reconnect', async () => {
  const closed = [];
  const h = await harness({ events: { onRoomClosed: (reason) => closed.push(reason) } });
  await h.room.join('deleted-room', 'Local');
  const pending = h.room.requestSocial('listRoomMembers');
  const rejected = assert.rejects(pending, /Room left/);
  h.reply({ type: 'roomClosed', reason: 'Room deleted' });
  await rejected;
  assert.equal(h.room.localParticipantId, null);
  assert.equal(h.room.currentRoomId, null);
  assert.equal(h.instances[0].closes, 1);
  assert.deepEqual(closed, ['Room deleted']);
  const before = h.sent.length;
  await h.signaling.onReconnected();
  assert.equal(h.sent.length, before, 'closed membership must not resume');
});

test('room closure also clears a waiting lobby membership', async () => {
  const closed = [];
  const h = await harness({
    joinReply: () => ({ type: 'lobbyWaiting', roomName: 'Waiting', participantCount: 1 }),
    events: { onRoomClosed: (reason) => closed.push(reason) },
  });
  assert.equal(await h.room.join('deleted-lobby', 'Local'), 'lobby');
  h.reply({ type: 'roomClosed', reason: 'Room deleted' });
  assert.equal(h.room.currentRoomId, null);
  assert.deepEqual(closed, ['Room deleted']);
});

test('temporary restart retains room intent and password, stops media, and automatically rejoins without capture', async () => {
  const closed = [];
  const h = await harness({ events: { onRoomClosed: (reason) => closed.push(reason) } });
  await h.room.join('retained-room', 'Local', 'retained-password');
  h.instances[0].audioEnabled = h.instances[0].videoEnabled = h.instances[0].isScreenSharing = true;
  const pending = assert.rejects(h.room.requestSocial('listRoomMembers'), /Server restarting/);
  h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
  await pending;
  assert.equal(h.room.currentRoomId, 'retained-room');
  assert.equal(h.room.nickname, 'Local');
  assert.equal(h.room.joinPassword, 'retained-password');
  assert.equal(h.room.connected, false);
  assert.equal(h.instances[0].closes, 1);
  assert.deepEqual(closed, []);
  assert.deepEqual(
    [h.room.audioEnabled, h.room.videoEnabled, h.room.isScreenSharing],
    [false, false, false],
  );
  assert.equal(h.recovery.at(-1)[0], 'reconnecting');
  assert.equal(
    h.sent.filter(({ type }) => type === 'joinRoom').length,
    1,
    'wait for a replacement socket',
  );
  h.signaling.onReconnected();
  await h.room.recoveryPromise;
  assert.equal(h.room.connected, true);
  assert.equal(h.room.rejoiningAfterRestart, false);
  assert.deepEqual(
    h.sent.filter(({ type }) => type === 'joinRoom'),
    [
      {
        type: 'joinRoom',
        roomId: 'retained-room',
        participantName: 'Local',
        password: 'retained-password',
      },
      {
        type: 'joinRoom',
        roomId: 'retained-room',
        participantName: 'Local',
        password: 'retained-password',
      },
    ],
  );
  assert.equal(
    h.sent.some(({ type }) => type === 'reconnect'),
    false,
    'restart cannot resume an old process transport',
  );
  assert.equal(h.instances.length, 2);
  assert.deepEqual(
    [h.room.audioEnabled, h.room.videoEnabled, h.room.isScreenSharing],
    [false, false, false],
  );
  assert.match(h.recovery.at(-1)[1], /microphone, camera, and screen sharing are off/);
});

test('a temporary restart rejoins a lobby without claiming admission or restarting media', async () => {
  const h = await harness({
    joinReply: () => ({ type: 'lobbyWaiting', roomName: 'Waiting', participantCount: 1 }),
  });
  await h.room.join('waiting-room', 'Guest');
  h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
  h.signaling.onReconnected();
  await h.room.recoveryPromise;
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 2);
  assert.equal(h.room.currentRoomId, 'waiting-room');
  assert.equal(h.room.localParticipantId, null);
  assert.equal(h.records.admissions, 0);
  assert.equal(h.instances.length, 0);
  assert.equal(h.room.connected, false, 'restored signaling is not lobby admission');
  assert.deepEqual(h.recovery.at(-1), [
    'connected',
    'Connection restored. Waiting for room admission.',
  ]);
});

test('rejoin notifies conversations while room intent is retained, then reclaims admitted sessions on further loss', async () => {
  const notifications = [];
  const setupStates = [];
  const h = await harness({
    joinReply: () => ({
      type: 'roomJoined',
      participantId: `membership-${notifications.length}`,
      participants: [],
      reconnectToken: 'reconnect-token',
    }),
    events: {
      onParticipantsChanged() {
        notifications.push(h.room.rejoiningAfterRestart);
      },
    },
    setup() {
      setupStates.push(h.room.restarting);
    },
  });
  await h.room.join('retained-room', 'Local');
  h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
  h.signaling.onReconnected();
  await h.room.recoveryPromise;
  assert.deepEqual(
    notifications,
    [false, true],
    'conversation activation must preserve the public draft',
  );
  assert.deepEqual(
    setupStates,
    [false, false],
    'media setup must already use the admitted reconnect token',
  );
  assert.equal(h.room.rejoiningAfterRestart, false);
  await h.room.leave();
});

for (const finish of ['leave', 'roomClosed', 'new-room']) {
  test(`${finish} cancels temporary restart intent and late failure callbacks`, async () => {
    const h = await harness();
    await h.room.join('old-room', 'Local');
    h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
    if (finish === 'leave') await h.room.leave();
    if (finish === 'roomClosed') h.reply({ type: 'roomClosed', reason: 'Room deleted' });
    if (finish === 'new-room') await h.room.join('new-room', 'Replacement');
    const count = h.sent.filter(({ type }) => type === 'joinRoom').length;
    if (finish !== 'new-room') {
      h.signaling.onReconnected();
      h.signaling.onReconnectFailed();
      await flush();
    }
    assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, count);
    assert.equal(h.room.rejoiningAfterRestart, false);
    assert.equal(h.room.currentRoomId, finish === 'new-room' ? 'new-room' : null);
    assert.ok(h.recovery.every(([state]) => state !== 'failed'));
  });
}

test('a stale reconnect result cannot replace a session freshly rejoined after restart', async () => {
  const stale = deferred();
  const h = await harness({ reconnect: () => stale.promise });
  await h.room.join('room', 'Local');
  const oldRecovery = h.room.attemptReconnect();
  await flush();
  h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
  await h.room.attemptReconnect();
  const generation = h.room.membershipVersion;
  stale.resolve({
    type: 'reconnectResult',
    success: true,
    participantId: 'retired',
    reconnectToken: 'retired-token',
  });
  await oldRecovery;
  assert.equal(h.room.membershipVersion, generation);
  assert.equal(h.room.reconnectToken, 'reconnect-token');
  assert.equal(h.room.connected, true);
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 2);
});

test('restart timeout leaves room intent available for an explicit user retry', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
  h.signaling.onReconnectFailed();
  assert.equal(h.room.currentRoomId, 'room');
  assert.equal(h.room.connected, false);
  assert.equal(h.recovery.at(-1)[0], 'failed');
  assert.match(h.recovery.at(-1)[1], /two minutes/);
  h.room.retryRecovery();
  await h.room.recoveryPromise;
  assert.equal(h.records.retries, 1);
  assert.equal(h.room.connected, true);
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 2);
});

test('user leave during a restart rejoin discards its late admission and media setup', async () => {
  const ready = deferred();
  let setups = 0;
  const h = await harness({ setup: () => (++setups === 2 ? ready.promise : undefined) });
  await h.room.join('room', 'Local');
  h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
  const rejoining = h.room.attemptReconnect();
  await flush();
  await h.room.leave();
  ready.resolve();
  await rejoining;
  assert.equal(h.room.currentRoomId, null);
  assert.equal(h.room.hasMedia, false);
  assert.equal(h.records.admissions, 0);
  assert.ok(h.recovery.every(([state]) => state !== 'connected' && state !== 'failed'));
});

test('a socket lost during restart admission retires its waiter before the next socket rejoins', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  h.reply({ type: 'serverRestarting', reason: 'Server shutting down' });
  const send = h.signaling.send;
  h.signaling.send = (message) => h.sent.push(message);
  const interrupted = h.room.attemptReconnect();
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 2);
  h.signaling.connected = false;
  h.signaling.onConnectionLost();
  await interrupted;
  assert.equal(h.room.rejoiningAfterRestart, true);
  assert.equal(h.room.currentRoomId, 'room');
  assert.equal(h.room.localParticipantId, null);
  assert.ok(h.recovery.every(([state]) => state !== 'failed'));
  h.signaling.connected = true;
  h.signaling.send = send;
  h.signaling.onReconnected();
  await h.room.recoveryPromise;
  assert.equal(h.room.connected, true);
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 3);
});

test('social responses correlate by request ID and action even when replies arrive out of order', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  const first = h.room.requestSocial('listRoomBans');
  const firstRequest = h.sent.at(-1);
  const second = h.room.requestSocial('listRoomMembers');
  const secondRequest = h.sent.at(-1);
  h.reply({
    type: 'socialResponse',
    requestId: firstRequest.requestId,
    action: 'listRoomMembers',
    data: { wrong: true },
  });
  assert.equal(h.room.socialRequests.size, 2);
  h.respond(secondRequest, { members: [], hasMore: false });
  assert.deepEqual(await second, { members: [], hasMore: false });
  h.respond(firstRequest, { bans: [], hasMore: false });
  assert.deepEqual(await first, { bans: [], hasMore: false });
  assert.equal(h.room.socialRequests.size, 0);
  h.respond(firstRequest, { bans: [{ stale: true }] });
  assert.equal(h.social.length, 2, 'unsolicited or duplicate replies do not update UI state');
});

test('social timeouts, send errors, server errors and leave remove pending requests', async () => {
  const h = await harness({
    fakeTimers: true,
    sendError: (message) => message.type === 'changeNickname',
  });
  await h.room.join('room', 'Local');
  const pending = h.room.requestSocial('listRoomBans');
  const timeout = h.timers.values().next().value;
  h.timers.clear();
  timeout();
  await assert.rejects(pending, /did not respond/);
  assert.equal(h.room.socialRequests.size, 0);
  await assert.rejects(h.room.requestSocial('changeNickname', { nickname: 'new' }), /Send failed/);
  assert.equal(h.room.socialRequests.size, 0);
  assert.equal(h.timers.size, 0);
  const rejected = h.room.requestSocial('listRoomReports');
  const request = h.sent.at(-1);
  h.reply({
    type: 'socialError',
    code: 'forbidden',
    requestId: request.requestId,
    message: 'Not a moderator',
  });
  await assert.rejects(rejected, /Not a moderator/);
  const abandoned = h.room.requestSocial('listRoomMembers');
  const rejection = assert.rejects(abandoned, /Room left/);
  await h.room.leave();
  await rejection;
  assert.equal(h.room.socialRequests.size, 0);
  assert.equal(h.timers.size, 0);
});

test('private messages and acknowledgments dispatch only through the social event hook', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  const message = {
    messageId: 'message',
    clientMessageId: 'draft',
    participantId: 'remote',
    participantName: 'Remote',
    recipientId: 'local',
    recipientName: 'Local',
    content: 'private',
    sentAt: new Date().toISOString(),
  };
  h.reply({ type: 'privateMessageReceived', message });
  h.reply({ type: 'messageAck', clientMessageId: 'draft', message });
  assert.equal(h.social.length, 2);
  h.room.sendPrivate('remote', 'outgoing', 'client-id', 1);
  assert.deepEqual(h.sent.at(-1), {
    type: 'privateMessage',
    targetParticipantId: 'remote',
    content: 'outgoing',
    clientMessageId: 'client-id',
    sequence: 1,
  });
});

test('a role change during a snapshot fetch requires a fresh snapshot before chat receives it', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  const pending = h.room.requestSocial('getRoomSnapshot');
  const first = h.sent.at(-1);
  h.reply({
    type: 'roleChanged',
    participantId: 'local',
    newRole: 'user',
    canReadSharedRoomAttachments: false,
  });
  const before = h.sent.length;
  h.respond(first, snapshot({ yourRole: 'member', canReadSharedRoomAttachments: true }));
  assert.equal(h.sent.length, before + 1);
  const fresh = h.sent.at(-1);
  assert.equal(fresh.type, 'getRoomSnapshot');
  assert.equal(h.room.role, 'user');
  h.respond(fresh, snapshot({ yourRole: 'user', canReadSharedRoomAttachments: false }));
  assert.equal((await pending).canReadSharedRoomAttachments, false);
  await h.room.leave();
});

test('snapshot restores nickname, role, sanctions and server permissions before social delivery', async () => {
  const h = await harness({ reconcileChanged: true });
  await h.room.join('room', 'Old nickname');
  const request = h.room.requestSocial('getRoomSnapshot');
  h.respond(
    h.sent.at(-1),
    snapshot({
      nickname: 'New nickname',
      yourRole: 'member',
      textMuted: true,
      camBanned: true,
      canChat: false,
      canBroadcast: false,
      localProducerIds: ['approved'],
    }),
  );
  await request;
  assert.equal(h.room.nickname, 'New nickname');
  assert.equal(h.room.role, 'member');
  assert.equal(h.room.textMuted, true);
  assert.equal(h.room.camBanned, true);
  assert.equal(h.room.canChat, false);
  assert.equal(h.room.canBroadcast, false);
  assert.deepEqual(h.instances[0].reconciled, [['approved']]);
  assert.equal(h.records.localChanges, 1);
  assert.throws(() => h.room.sendChat('blocked', 'draft', 1), /not allowed/);
  h.reply({ type: 'textUnmuted', participantId: 'local' });
  assert.equal(
    h.room.canChat,
    true,
    'a later moderation event invalidates stale permission snapshots',
  );
  h.reply({
    type: 'roleChanged',
    participantId: 'local',
    newRole: 'user',
    canReadSharedRoomAttachments: false,
  });
  h.reply({
    type: 'roomSettingsChanged',
    settings: {
      moderated: true,
      allowChat: true,
      guestsCanBroadcast: true,
      nameStyle: automaticStyle,
      historyRetentionDays: 0,
      topicStyle: automaticStyle,
    },
  });
  assert.equal(h.room.canChat, false);
  h.reply({
    type: 'roleChanged',
    participantId: 'local',
    newRole: 'member',
    canReadSharedRoomAttachments: true,
  });
  assert.equal(h.room.canChat, true);
});

test('moderated-room chat is gated before any snapshot, and nickname broadcasts update local state', async () => {
  const h = await harness({ role: 'guest', settings: { moderated: true, allowChat: true } });
  await h.room.join('room', 'Guest');
  assert.equal(h.room.canChat, false);
  h.reply({ type: 'nicknameChanged', participantId: 'local', nickname: 'Alias' });
  assert.equal(h.room.nickname, 'Alias');
  h.reply({
    type: 'roleChanged',
    participantId: 'local',
    newRole: 'member',
    canReadSharedRoomAttachments: true,
  });
  h.room.sendChat('allowed', 'draft', 1);
  assert.equal(h.sent.at(-1).type, 'chatMessage');
});

test('a media-free departure carries the latest nickname only once, even after duplicate notices', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  h.reply({
    type: 'participantJoined',
    participantId: 'remote',
    participantName: 'Original name',
    role: 'user',
    authenticated: true,
  });
  h.reply({ type: 'nicknameChanged', participantId: 'remote', nickname: 'Room nickname' });
  assert.equal(h.room.getParticipants().get('remote').producers.size, 0);
  h.reply({ type: 'participantLeft', participantId: 'remote' });
  h.reply({ type: 'participantLeft', participantId: 'remote' });
  assert.deepEqual(h.records.departureNames, [{ id: 'remote', name: 'Room nickname' }]);
  assert.equal(h.room.getParticipants().has('remote'), false);
  assert.deepEqual(h.tracks, []);
  await h.room.leave();
});

test('retained reconnect reports a missing peer once while fresh-session cleanup stays silent', async () => {
  let expired = false;
  const h = await harness({
    reconnect: () =>
      expired ? { type: 'reconnectResult', success: false, participantId: 'local' } : undefined,
  });
  await h.room.join('room', 'Local');
  const joinPeer = (id) =>
    h.reply({
      type: 'participantJoined',
      participantId: id,
      participantName: `Name of ${id}`,
      role: 'user',
      authenticated: false,
    });
  joinPeer('departed');
  const resume = h.room.attemptReconnect();
  await flush();
  const request = h.sent.at(-1);
  assert.equal(request.type, 'getRoomSnapshot');
  h.respond(request, snapshot());
  await resume;
  assert.deepEqual(h.records.departureNames, [{ id: 'departed', name: 'Name of departed' }]);
  const repeat = h.room.requestSocial('getRoomSnapshot');
  h.respond(h.sent.at(-1), snapshot());
  await repeat;
  assert.equal(h.records.departureNames.length, 1, 'the same empty roster adds no duplicate');
  joinPeer('still-present');
  expired = true;
  await h.room.attemptReconnect();
  assert.ok(h.records.departures.includes('still-present'), 'fresh joining cleans up old tiles');
  assert.deepEqual(
    h.records.departureNames,
    [{ id: 'departed', name: 'Name of departed' }],
    'fresh-session cleanup does not announce that an otherwise present peer left',
  );
  await h.room.leave();
});

test('snapshot reconciles paused tracks and removes departed participants without duplicate consumers', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  h.reply({
    type: 'participantJoined',
    participantId: 'remote',
    participantName: 'Remote',
    role: 'user',
    authenticated: true,
  });
  h.reply({
    type: 'newProducer',
    participantId: 'remote',
    producerId: 'camera',
    kind: 'video',
    source: 'camera',
  });
  await flush();
  assert.equal(h.tracks.length, 1);
  const remote = {
    id: 'remote',
    name: 'Renamed',
    role: 'member',
    authenticated: true,
    producers: [{ id: 'camera', kind: 'video', source: 'camera' }],
  };
  let request = h.room.requestSocial('getRoomSnapshot');
  h.respond(h.sent.at(-1), snapshot({ participants: [remote], pausedProducerIds: ['camera'] }));
  await request;
  assert.equal(h.removed.length, 1);
  assert.equal(h.room.getParticipants().get('remote').name, 'Renamed');
  request = h.room.requestSocial('getRoomSnapshot');
  h.respond(h.sent.at(-1), snapshot({ participants: [remote] }));
  await request;
  assert.equal(h.tracks.length, 2, 'resume renders the already-created consumer');
  request = h.room.requestSocial('getRoomSnapshot');
  h.respond(h.sent.at(-1), snapshot());
  await request;
  assert.equal(h.room.getParticipants().size, 0);
  assert.deepEqual(h.instances[0].closedConsumers, ['camera']);
});

test('consumer jobs serialize and late completion cannot restore a departed participant', async () => {
  const gate = deferred(),
    consumed = [];
  const h = await harness({
    consume: (id) => {
      consumed.push(id);
      return id === 'first' ? gate.promise : { id };
    },
  });
  await h.room.join('room', 'Local');
  h.reply({
    type: 'participantJoined',
    participantId: 'remote',
    participantName: 'Remote',
    role: 'user',
    authenticated: true,
  });
  h.reply({
    type: 'newProducer',
    participantId: 'remote',
    producerId: 'first',
    kind: 'audio',
    source: 'microphone',
  });
  h.reply({
    type: 'newProducer',
    participantId: 'remote',
    producerId: 'first',
    kind: 'audio',
    source: 'microphone',
  });
  h.reply({
    type: 'newProducer',
    participantId: 'remote',
    producerId: 'second',
    kind: 'video',
    source: 'camera',
  });
  await flush();
  assert.deepEqual(consumed, ['first']);
  const request = h.room.requestSocial('getRoomSnapshot');
  h.respond(
    h.sent.at(-1),
    snapshot({
      participants: [
        {
          id: 'remote',
          name: 'Remote',
          role: 'user',
          authenticated: true,
          producers: [
            { id: 'first', kind: 'audio', source: 'microphone' },
            { id: 'second', kind: 'video', source: 'camera' },
          ],
        },
      ],
    }),
  );
  await request;
  h.reply({ type: 'participantLeft', participantId: 'remote' });
  gate.resolve({ id: 'late-track' });
  await flush();
  assert.deepEqual(consumed, ['first']);
  assert.deepEqual(h.tracks, []);
  assert.ok(h.instances[0].closedConsumers.includes('first'));
});

test('a snapshot response cannot resurrect media after leaving while consumption is pending', async () => {
  const gate = deferred();
  const h = await harness({ consume: () => gate.promise });
  await h.room.join('room', 'Local');
  const request = h.room.requestSocial('getRoomSnapshot');
  const wireRequest = h.sent.at(-1);
  h.respond(
    wireRequest,
    snapshot({
      participants: [
        {
          id: 'remote',
          name: 'Remote',
          role: 'user',
          authenticated: true,
          producers: [{ id: 'camera', kind: 'video', source: 'camera' }],
        },
      ],
    }),
  );
  await request;
  await flush();
  await h.room.leave();
  gate.resolve({ id: 'late' });
  await flush();
  h.respond(wireRequest, snapshot({ nickname: 'stale' }));
  assert.equal(h.room.localParticipantId, null);
  assert.equal(h.room.nickname, '');
  assert.equal(h.room.hasMedia, false);
  assert.deepEqual(h.tracks, []);
});

test('snapshot errors do not force a successfully resumed room to rejoin', async () => {
  const h = await harness();
  await h.room.join('room', 'Local', 'private-password');
  const reconnect = h.room.attemptReconnect();
  await flush();
  const request = h.sent.find((message) => message.type === 'getRoomSnapshot');
  assert.ok(request);
  h.reply({
    type: 'socialError',
    code: 'rate_limited',
    requestId: request.requestId,
    message: 'Room requests are rate limited',
  });
  await reconnect;
  assert.equal(h.sent.filter((message) => message.type === 'joinRoom').length, 1);
  assert.equal(h.instances[0].closes, 0);
  assert.equal(h.instances[0].resumptions, 1);
  assert.equal(h.room.connected, true);
  assert.equal(h.room.reconnectToken, 'rotated-token');
  assert.equal(h.recovery.at(-1)[0], 'connected');
});

test('media controls resume only after the retained session snapshot is reconciled', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  const media = h.instances[0];
  h.signaling.connected = false;
  h.signaling.onConnectionLost();
  assert.equal(media.suspensions, 1);
  h.signaling.connected = true;
  const reconnect = h.room.attemptReconnect();
  await flush();
  assert.equal(media.resumptions, 0);
  const request = h.sent.at(-1);
  assert.equal(request.type, 'getRoomSnapshot');
  h.respond(request, snapshot());
  await reconnect;
  assert.equal(media.resumptions, 1);
  assert.deepEqual(media.reconciled, [[]]);
  assert.equal(media.closes, 0);
  await h.room.leave();
});

for (const stage of ['disconnected', 'snapshot']) {
  test(`receiver repair requested while ${stage} waits for retained membership and preserves publishing`, async (t) => {
    const errors = [];
    const h = await harness({ events: { onBackgroundError: (message) => errors.push(message) } });
    t.after(() => h.room.leave());
    await h.room.join('room', 'Local');
    const media = h.instances[0];
    media.audioEnabled = media.videoEnabled = media.isScreenSharing = true;
    h.signaling.connected = false;
    h.signaling.onConnectionLost();
    if (stage === 'disconnected') media.onTransportRebuildRequired('recv');
    assert.equal(media.replacements, 0);
    h.signaling.connected = true;
    const recovery = h.room.attemptReconnect();
    await flush();
    if (stage === 'snapshot') media.onTransportRebuildRequired('recv');
    assert.equal(media.replacements, 0, 'snapshot ownership must settle before receiver mutation');
    h.respond(h.sent.at(-1), snapshot());
    await recovery;
    assert.equal(media.resumptions, 1);
    assert.equal(media.replacements, 1);
    assert.equal(media.closes, 0);
    assert.deepEqual(
      [h.room.audioEnabled, h.room.videoEnabled, h.room.isScreenSharing],
      [true, true, true],
    );
    assert.equal(h.room.receiveRecovering, false);
    assert.equal(h.room.receiveNeedsRepair, false);
    assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
    assert.deepEqual(errors, []);
  });
}

test('disconnect during receiver replacement allows current retry without stale cleanup changing its state', async (t) => {
  const first = deferred();
  const second = deferred();
  const h = await harness({
    replaceReceive: (media) => (media.replacements === 1 ? first.promise : second.promise),
  });
  t.after(() => h.room.leave());
  await h.room.join('room', 'Local');
  const media = h.instances[0];
  media.audioEnabled = media.videoEnabled = media.isScreenSharing = true;
  const oldRefresh = h.room.refreshIncomingMedia();
  const rejected = assert.rejects(oldRefresh, /room connection changed/);
  assert.equal(h.room.receiveRecovering, true);
  h.signaling.connected = false;
  h.signaling.onConnectionLost();
  assert.equal(h.room.receiveRecovering, false, 'a disconnected action no longer owns health');
  assert.equal(h.room.receiveNeedsRepair, true);
  h.signaling.connected = true;
  const recovery = h.room.attemptReconnect();
  await flush();
  h.respond(h.sent.at(-1), snapshot());
  await flush();
  assert.equal(media.replacements, 2);
  assert.equal(h.room.receiveRecovering, true);
  first.resolve();
  await rejected;
  assert.equal(h.room.receiveRecovering, true, 'old finally must not clear the current repair');
  assert.equal(h.room.receiveNeedsRepair, true);
  second.resolve();
  await recovery;
  assert.equal(h.room.receiveRecovering, false);
  assert.equal(h.room.receiveNeedsRepair, false);
  assert.equal(h.room.connected, true);
  assert.equal(media.closes, 0);
  assert.deepEqual(
    [h.room.audioEnabled, h.room.videoEnabled, h.room.isScreenSharing],
    [true, true, true],
  );
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
});

test('failed deferred receiver repair reports incoming failure without rejoining or stopping publishing', async (t) => {
  const errors = [];
  const h = await harness({
    replaceReceive: () => Promise.reject(new Error('Worker unavailable')),
    events: { onBackgroundError: (message) => errors.push(message) },
  });
  t.after(() => h.room.leave());
  await h.room.join('room', 'Local');
  const media = h.instances[0];
  media.audioEnabled = true;
  h.signaling.connected = false;
  h.signaling.onConnectionLost();
  media.onTransportRebuildRequired('recv');
  h.signaling.connected = true;
  const recovery = h.room.attemptReconnect();
  await flush();
  h.respond(h.sent.at(-1), snapshot());
  await recovery;
  assert.equal(media.replacements, 1);
  assert.equal(media.closes, 0);
  assert.equal(h.room.audioEnabled, true);
  assert.equal(h.room.connected, true);
  assert.equal(h.room.receiveRecovering, false);
  assert.equal(h.room.receiveFailed, true);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /Incoming media could not be repaired/);
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
});

for (const boundary of ['leave', 'new membership']) {
  test(`receiver repair intent and late completion cannot survive ${boundary}`, async (t) => {
    const pending = deferred();
    const h = await harness({ replaceReceive: () => pending.promise });
    t.after(() => h.room.leave());
    await h.room.join('room', 'Local');
    const retired = h.instances[0];
    const oldRefresh = h.room.refreshIncomingMedia();
    const rejected = assert.rejects(oldRefresh, /room connection changed/);
    h.signaling.connected = false;
    h.signaling.onConnectionLost();
    retired.onTransportRebuildRequired('recv');
    assert.equal(h.room.receiveNeedsRepair, true);
    await h.room.leave();
    h.signaling.connected = true;
    if (boundary === 'new membership') await h.room.join('different-room', 'Local');
    retired.onTransportRebuildRequired('recv');
    pending.resolve();
    await rejected;
    const recovery = h.room.attemptReconnect();
    if (boundary === 'new membership') {
      await flush();
      h.respond(h.sent.at(-1), snapshot());
      await recovery;
      assert.equal(h.instances[1].replacements, 0);
    } else await recovery;
    assert.equal(h.room.receiveNeedsRepair, false);
    assert.equal(h.room.receiveRecovering, false);
    assert.equal(retired.replacements, 1);
  });
}

for (const stage of ['reconnect', 'snapshot']) {
  test(`a second disconnect during ${stage} retires the old recovery without destroying live media`, async () => {
    const pending = deferred();
    let calls = 0;
    const h = await harness({
      reconnect: () => (stage === 'reconnect' && calls++ === 0 ? pending.promise : undefined),
    });
    await h.room.join('room', 'Local');
    const media = h.instances[0];
    h.signaling.onConnectionLost();
    const oldRecovery = h.room.attemptReconnect();
    await flush();
    h.signaling.connected = false;
    h.signaling.onConnectionLost();
    h.signaling.connected = true;
    const currentRecovery = h.room.attemptReconnect();
    await flush();
    if (stage === 'reconnect') pending.reject(new Error('Old socket closed'));
    await oldRecovery;
    assert.equal(media.closes, 0);
    assert.equal(media.resumptions, 0);
    assert.equal(h.sent.filter((message) => message.type === 'reconnect').length, 2);
    assert.equal(h.sent.filter((message) => message.type === 'joinRoom').length, 1);
    h.respond(h.sent.at(-1), snapshot());
    await currentRecovery;
    assert.equal(media.resumptions, 1);
    assert.equal(h.room.connected, true);
    await h.room.leave();
  });
}

test('malformed snapshot rejects its request without partially replacing room state', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  const request = h.room.requestSocial('getRoomSnapshot');
  h.respond(h.sent.at(-1), {
    participants: [{ id: 'broken' }],
    yourRole: 'owner',
    nickname: 'Invalid',
  });
  await assert.rejects(request, /incomplete/);
  assert.equal(h.room.role, 'user');
  assert.equal(h.room.nickname, 'Local');
  assert.equal(h.social.length, 0);
});

test('full reconnect retains the room password in memory and prompts for a replacement challenge', async () => {
  let joins = 0,
    prompts = 0;
  const h = await harness({
    reconnect: () => ({ type: 'reconnectResult', success: false, participantId: 'local' }),
    joinReply: () => (++joins === 2 ? { type: 'roomPasswordRequired' } : undefined),
    events: {
      onPasswordRequired: async () => {
        prompts++;
        return 'replacement-password';
      },
    },
  });
  await h.room.join('room', 'Local', 'remembered-password');
  await h.room.attemptReconnect();
  const requests = h.sent.filter((message) => message.type === 'joinRoom');
  assert.equal(requests[1].password, 'remembered-password');
  assert.equal(requests[2].password, 'replacement-password');
  assert.equal(prompts, 1);
  assert.equal(h.records.admissions, 1);
  assert.equal(h.room.connected, true);
  await h.room.leave();
  assert.equal(h.room.joinPassword, undefined);
});

test('expired sessions clear local media before a password prompt and rejoin without capture', async () => {
  const answer = deferred();
  const mediaChanges = [];
  let joins = 0;
  const h = await harness({
    reconnect: () => ({ type: 'reconnectResult', success: false, participantId: 'local' }),
    joinReply: () => (++joins === 2 ? { type: 'roomPasswordRequired' } : undefined),
    events: {
      onPasswordRequired: () => answer.promise,
      onLocalMediaChanged: () =>
        mediaChanges.push({
          ready: h.room.hasMedia,
          audio: h.room.audioEnabled,
          video: h.room.videoEnabled,
          screen: h.room.isScreenSharing,
        }),
    },
  });
  await h.room.join('room', 'Local');
  const original = h.instances[0];
  original.audioEnabled = original.videoEnabled = original.isScreenSharing = true;
  const membership = h.room.membershipVersion;
  const reconnect = h.room.attemptReconnect();
  await flush();
  assert.equal(joins, 2, 'password challenge must still be pending');
  assert.equal(original.closes, 1);
  assert.deepEqual(mediaChanges, [{ ready: false, audio: false, video: false, screen: false }]);
  assert.equal(h.room.connected, false);
  answer.resolve('replacement-password');
  await reconnect;
  assert.equal(h.room.connected, true);
  assert.ok(h.room.membershipVersion > membership);
  assert.equal(h.instances.length, 2);
  assert.equal(h.instances[1].closes, 0);
  assert.deepEqual(
    [h.room.audioEnabled, h.room.videoEnabled, h.room.isScreenSharing],
    [false, false, false],
  );
  assert.match(h.recovery.at(-1)[1], /microphone, camera, and screen sharing are off/);
  assert.match(h.recovery.at(-1)[1], /turn them on when you are ready/);
  // The fixture deliberately supplies no capture methods: joining only sets up
  // transports. Any attempted publication would fail the connected assertions.
  assert.ok(h.sent.every(({ type }) => type === 'joinRoom' || type === 'reconnect'));
});

test('a failed fresh join still clears the expired session media and reports recovery failure', async () => {
  let joins = 0;
  const h = await harness({
    reconnect: () => ({ type: 'reconnectResult', success: false, participantId: 'local' }),
    joinReply: () =>
      ++joins === 2
        ? { type: 'error', code: 'not_found', message: 'Room no longer available' }
        : undefined,
  });
  await h.room.join('room', 'Local');
  h.instances[0].audioEnabled = h.instances[0].videoEnabled = true;
  await h.room.attemptReconnect();
  assert.equal(h.instances[0].closes, 1);
  assert.equal(h.records.localChanges, 1);
  assert.equal(h.room.hasMedia, false);
  assert.equal(h.room.localParticipantId, null);
  assert.equal(h.room.connected, false);
  assert.deepEqual(h.recovery.at(-1), ['failed', 'Room no longer available']);
});

for (const notification of [
  'onRecoveryState',
  'onParticipantLeft',
  'onLocalMediaChanged',
  'onAdmissionComplete',
]) {
  test(`leaving from ${notification} retires the expired-session recovery`, async () => {
    const h = await harness({
      reconnect: () => ({ type: 'reconnectResult', success: false, participantId: 'local' }),
      events: {
        [notification]: () => {
          void h.room.leave();
        },
      },
    });
    await h.room.join('room', 'Local');
    h.room.getParticipants().set('remote', {
      id: 'remote',
      name: 'Remote',
      role: 'user',
      producers: new Map(),
    });
    await h.room.attemptReconnect();
    assert.equal(h.room.currentRoomId, null);
    assert.equal(h.room.localParticipantId, null);
    assert.equal(h.room.hasMedia, false);
    assert.equal(h.records.admissions, 0);
    assert.ok(h.recovery.every(([state]) => state !== 'connected' && state !== 'failed'));
    assert.equal(
      h.sent.filter(({ type }) => type === 'joinRoom').length,
      notification === 'onAdmissionComplete' ? 2 : 1,
      'retired recovery must not start or report a later membership',
    );
  });
}

test('leaving during the reconnect password prompt prevents a late answer from joining', async () => {
  const answer = deferred();
  let joins = 0;
  const h = await harness({
    reconnect: () => ({ type: 'reconnectResult', success: false, participantId: 'local' }),
    joinReply: () => (++joins === 2 ? { type: 'roomPasswordRequired' } : undefined),
    events: { onPasswordRequired: () => answer.promise },
  });
  await h.room.join('room', 'Local');
  const reconnect = h.room.attemptReconnect();
  await flush();
  await h.room.leave();
  answer.resolve('too-late');
  await reconnect;
  assert.equal(h.sent.filter((message) => message.type === 'joinRoom').length, 2);
  assert.equal(h.room.localParticipantId, null);
  assert.equal(h.records.admissions, 0);
  assert.ok(h.recovery.every(([state]) => state !== 'failed'));
});

test('leave during media setup cancels joining and closes the captured manager', async () => {
  const gate = deferred();
  const h = await harness({ setup: () => gate.promise });
  const joining = h.room.join('room', 'Local');
  const rejected = assert.rejects(joining, /cancelled/);
  await flush();
  await h.room.leave();
  gate.resolve();
  await rejected;
  assert.equal(h.room.hasMedia, false);
  assert.equal(h.room.localParticipantId, null);
  assert.ok(h.instances[0].closes >= 1);
  assert.equal(h.records.admissions, 0);
});

for (const setupFinishes of ['before-reconnect', 'after-reconnect']) {
  test(`an interrupted initial media setup recovers when it finishes ${setupFinishes}`, async (t) => {
    const setup = deferred();
    let setups = 0;
    const h = await harness({ setup: () => (++setups === 1 ? setup.promise : undefined) });
    t.after(() => h.room.leave());
    const joining = h.room.join('room', 'Local', 'retained-password');
    await flush();
    h.signaling.connected = false;
    h.signaling.onConnectionLost();
    if (setupFinishes === 'before-reconnect') {
      setup.reject(new Error('WebSocket closed'));
      await joining;
    }
    h.signaling.connected = true;
    h.signaling.onReconnected();
    const recovery = h.room.recoveryPromise;
    if (setupFinishes === 'after-reconnect') {
      await flush();
      setup.resolve();
      await joining;
    }
    await flush();
    // A successful retained reconnect must retire partial server transports
    // through a fresh admission, not leave a permanently chat-only membership.
    assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 2);
    await recovery;
    assert.equal(h.room.connected, true);
    assert.equal(h.room.hasMedia, true);
    assert.ok(h.instances[0].closes >= 1);
    assert.equal(h.instances[1].closes, 0);
    assert.deepEqual(
      [h.room.audioEnabled, h.room.videoEnabled, h.room.isScreenSharing],
      [false, false, false],
    );
  });
}

for (const disconnected of [false, true]) {
  test(`unsupported TURN refresh rebuilds media ${disconnected ? 'after reclaiming a disconnected session' : 'on the current connection'}`, async (t) => {
    const h = await harness();
    t.after(() => h.room.leave());
    await h.room.join('room', 'Local');
    const old = h.instances[0];
    old.audioEnabled = old.videoEnabled = true;
    if (disconnected) {
      h.signaling.connected = false;
      h.signaling.onConnectionLost();
    }
    old.onTransportRebuildRequired();
    assert.equal(old.closes, 1);
    if (disconnected) {
      assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
      h.signaling.connected = true;
      h.signaling.onReconnected();
    }
    await h.room.recoveryPromise;
    assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 2);
    assert.equal(h.room.hasMedia, true);
    assert.equal(h.room.connected, true);
    assert.deepEqual(
      [h.room.audioEnabled, h.room.videoEnabled, h.room.isScreenSharing],
      [false, false, false],
    );
    old.onTransportRebuildRequired();
    await flush();
    assert.equal(
      h.sent.filter(({ type }) => type === 'joinRoom').length,
      2,
      'retired handlers cannot rejoin the new session',
    );
  });
}

test('unsupported TURN refresh during retained recovery waits for the current session before rejoining', async (t) => {
  const response = deferred();
  const h = await harness({ reconnect: () => response.promise });
  t.after(() => h.room.leave());
  await h.room.join('room', 'Local');
  const recovering = h.room.attemptReconnect();
  h.instances[0].onTransportRebuildRequired();
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
  response.resolve({
    type: 'reconnectResult',
    success: true,
    participantId: 'local',
    reconnectToken: 'fresh',
  });
  await recovering;
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 2);
  assert.equal(h.room.hasMedia, true);
  assert.equal(h.room.connected, true);
});

test('leaving from the TURN refresh notification prevents automatic rejoining', async (t) => {
  let leave;
  const h = await harness({
    events: {
      onLocalMediaChanged: () => {
        leave = h.room.leave();
      },
    },
  });
  t.after(() => h.room.leave());
  await h.room.join('room', 'Local');
  h.instances[0].onTransportRebuildRequired();
  await leave;
  await flush();
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
  assert.equal(h.room.hasMedia, false);
  assert.equal(h.room.localParticipantId, null);
});

test('a disconnect from the TURN refresh notification preserves session recovery before rejoining', async (t) => {
  const h = await harness({
    events: {
      onRecoveryState(state) {
        if (state === 'reconnecting') {
          h.signaling.connected = false;
          h.signaling.onConnectionLost();
        }
      },
    },
  });
  t.after(() => h.room.leave());
  await h.room.join('room', 'Local');
  h.instances[0].onTransportRebuildRequired();
  await flush();
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
  assert.equal(h.room.localParticipantId, 'local');
  assert.equal(h.room.hasMedia, false);
  assert.equal(h.room.restarting, false, 'the next socket must reclaim the existing session');
});

test('an ordinary browser media setup failure stays chat-only across a retained reconnect', async (t) => {
  const h = await harness({ setup: () => Promise.reject(new Error('Unsupported browser')) });
  t.after(() => h.room.leave());
  await h.room.join('room', 'Local');
  h.signaling.onConnectionLost();
  const recovery = h.room.attemptReconnect();
  await flush();
  h.respond(h.sent.at(-1), snapshot());
  await recovery;
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 1);
  assert.equal(h.instances.length, 1);
  assert.equal(h.room.connected, true);
  assert.equal(h.room.hasMedia, false);
});

test('a second disconnect while an expired session rejoins retires admission before retrying', async (t) => {
  const h = await harness({
    fakeTimers: true,
    reconnect: () => ({ type: 'reconnectResult', success: false, participantId: 'local' }),
  });
  t.after(() => h.room.leave());
  await h.room.join('room', 'Local');
  const send = h.signaling.send;
  h.signaling.send = (message) => h.sent.push(message);
  let finished = false;
  const firstRecovery = h.room.attemptReconnect().then(() => {
    finished = true;
  });
  await flush();
  h.signaling.connected = false;
  h.signaling.onConnectionLost();
  await flush();
  assert.equal(finished, true, 'the retired admission must not wait for its timeout');
  await firstRecovery;
  h.signaling.send = send;
  h.signaling.connected = true;
  h.signaling.onReconnected();
  await h.room.recoveryPromise;
  assert.equal(h.room.connected, true);
  assert.equal(h.room.hasMedia, true);
  assert.equal(h.sent.filter(({ type }) => type === 'joinRoom').length, 3);
  assert.ok(h.recovery.every(([state]) => state !== 'failed'));
});

for (const admission of ['restart', 'lobby']) {
  test(`a disconnect during ${admission} media setup cannot report a connected room`, async (t) => {
    const setup = deferred();
    let setups = 0;
    const h = await harness({
      setup: () => (++setups === (admission === 'restart' ? 2 : 1) ? setup.promise : undefined),
      joinReply:
        admission === 'lobby'
          ? () => ({ type: 'lobbyWaiting', roomName: 'Room', participantCount: 1 })
          : undefined,
    });
    t.after(() => h.room.leave());
    await h.room.join('room', 'Local');
    let recovery;
    if (admission === 'restart') {
      h.reply({ type: 'serverRestarting', reason: 'Restart' });
      recovery = h.room.attemptReconnect();
    } else {
      h.reply({ type: 'lobbyAdmitted' });
      h.reply({
        type: 'roomJoined',
        participantId: 'local',
        participants: [],
        reconnectToken: 'admitted',
      });
    }
    await flush();
    h.signaling.connected = false;
    h.signaling.onConnectionLost();
    setup.resolve();
    await recovery;
    await flush();
    assert.equal(h.room.hasMedia, false);
    assert.equal(h.records.admissions, 0);
    assert.ok(h.recovery.every(([state]) => state !== 'connected'));
  });
}

test('an older setup result cannot close or replace a newer room membership', async () => {
  const first = deferred();
  let setups = 0;
  const h = await harness({ setup: () => (++setups === 1 ? first.promise : undefined) });
  const oldJoin = h.room.join('old-room', 'Old');
  const rejection = assert.rejects(oldJoin, /cancelled/);
  await flush();
  await h.room.join('new-room', 'New');
  first.resolve();
  await rejection;
  assert.equal(h.room.currentRoomId, 'new-room');
  assert.equal(h.room.nickname, 'New');
  assert.equal(h.room.hasMedia, true);
  assert.equal(h.instances[1].closes, 0);
});

test('lobby admission cannot complete after leaving during media setup', async () => {
  const gate = deferred();
  const h = await harness({
    setup: () => gate.promise,
    joinReply: () => ({ type: 'lobbyWaiting', roomName: 'Room', participantCount: 1 }),
  });
  assert.equal(await h.room.join('room', 'Local'), 'lobby');
  h.reply({ type: 'lobbyAdmitted' });
  h.reply({
    type: 'roomJoined',
    participantId: 'local',
    participants: [],
    yourRole: 'user',
    reconnectToken: 'admitted',
  });
  await flush();
  await h.room.leave();
  gate.resolve();
  await flush();
  assert.equal(h.records.admissions, 0);
  assert.equal(h.room.hasMedia, false);
});

test('join timeout restores the normal handler and allows a later independent join', async () => {
  const h = await harness({ fakeTimers: true, autoJoin: false });
  const handler = h.signaling.onMessage;
  const joining = h.room.join('room', 'Local');
  const timeout = h.timers.values().next().value;
  h.timers.clear();
  timeout();
  await assert.rejects(joining, /Timeout/);
  assert.equal(h.signaling.onMessage, handler);
  const retry = h.room.join('room', 'Local');
  h.reply({
    type: 'roomJoined',
    participantId: 'local',
    participants: [],
    yourRole: 'user',
    reconnectToken: 'fresh',
  });
  await retry;
  assert.equal(h.signaling.onMessage, handler);
  assert.equal(h.timers.size, 0);
});

test('a join asks for the preferred look and keeps the looks the room reports', async () => {
  const h = await harness({
    joinReply: () => ({
      type: 'roomJoined',
      participantId: 'local',
      participants: [
        {
          id: 'alice',
          name: 'Alice',
          role: 'user',
          producers: [],
          chatStyle: { color: 'rose', style: 'text' },
        },
      ],
      yourRole: 'user',
      reconnectToken: 'reconnect-token',
      // An account's saved look outranks the one this browser asked for.
      yourChatStyle: { color: 'teal', style: 'accent' },
    }),
  });
  assert.equal(h.room.chatStyle, null);
  h.room.preferChatStyle({ color: 'violet', style: 'bubble' });
  await h.room.join('room', 'Local');
  const join = h.sent.find((message) => message.type === 'joinRoom');
  assert.deepEqual(join.chatStyle, { color: 'violet', style: 'bubble' });
  assert.deepEqual(h.room.chatStyle, { color: 'teal', style: 'accent' });
  assert.deepEqual(h.room.getParticipants().get('alice').chatStyle, {
    color: 'rose',
    style: 'text',
  });

  const plain = await harness();
  await plain.room.join('room', 'Local');
  assert.equal('chatStyle' in plain.sent.find((message) => message.type === 'joinRoom'), false);
});

test('look changes update the roster and the local look, and reach the social hook', async () => {
  let changes = 0;
  const h = await harness({ events: { onParticipantsChanged: () => changes++ } });
  await h.room.join('room', 'Local');
  h.reply({
    type: 'participantJoined',
    participantId: 'bob',
    participantName: 'Bob',
    role: 'user',
    authenticated: false,
    chatStyle: { color: 'lime', style: 'bubble' },
  });
  assert.deepEqual(h.room.getParticipants().get('bob').chatStyle, {
    color: 'lime',
    style: 'bubble',
  });
  const before = changes;
  h.reply({
    type: 'chatStyleChanged',
    participantId: 'bob',
    chatStyle: { color: null, style: 'text' },
  });
  assert.deepEqual(h.room.getParticipants().get('bob').chatStyle, { color: null, style: 'text' });
  h.reply({
    type: 'chatStyleChanged',
    participantId: 'local',
    chatStyle: { color: 'amber', style: 'accent' },
  });
  assert.deepEqual(h.room.chatStyle, { color: 'amber', style: 'accent' });
  assert.equal(changes - before, 2);
  assert.deepEqual(
    h.social.map((message) => message.type),
    ['chatStyleChanged', 'chatStyleChanged'],
  );

  const request = h.room.requestSocial('getRoomSnapshot');
  h.respond(
    h.sent.at(-1),
    snapshot({
      participants: [
        {
          id: 'carol',
          name: 'Carol',
          role: 'user',
          producers: [],
          chatStyle: { color: 'pink', style: 'accent' },
        },
      ],
    }),
  );
  await request;
  assert.deepEqual(h.room.getParticipants().get('carol').chatStyle, {
    color: 'pink',
    style: 'accent',
  });
});

test('setting a look asks the room and adopts the look it applied', async () => {
  const h = await harness();
  await h.room.join('room', 'Local');
  const change = h.room.setChatStyle({ color: 'sky', style: 'bubble' });
  const request = h.sent.at(-1);
  assert.equal(request.type, 'setChatStyle');
  assert.deepEqual(request.chatStyle, { color: 'sky', style: 'bubble' });
  h.respond(request, { chatStyle: { color: 'sky', style: 'bubble' } });
  assert.deepEqual(await change, { color: 'sky', style: 'bubble' });
  assert.deepEqual(h.room.chatStyle, { color: 'sky', style: 'bubble' });
});
