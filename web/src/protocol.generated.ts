// Generated from the Rust wire types by `cargo run -q -p xtask -- protocol-ts`.
// Do not edit: change the Rust types and limits xtask/src/protocol_ts.rs lists and regenerate.

import type {
  DtlsParameters,
  IceCandidate,
  IceParameters,
  RtpCapabilities,
  RtpCapabilities as RtpCapabilitiesFinalized,
  RtpParameters,
} from 'mediasoup-client/types';

export const MEDIA_KINDS = ['audio', 'video'] as const;
export type MediaKind = (typeof MEDIA_KINDS)[number];

/** The fewest NFC-normalized characters a new password may have. */
export const MIN_PASSWORD_CHARS = 15;
/**
 * The most NFC-normalized characters, counted as characters so scripts with multi-byte
 * letters are neither admitted short nor refused long.
 */
export const MAX_PASSWORD_CHARS = 128;
/** Bounds the hashing input; 128 characters of any script fit within it. */
export const MAX_PASSWORD_BYTES = 512;
/**
 * The longest account display name in bytes; the profile form caps its field at as many
 * characters (mirrored into the browser contract by `protocol-ts`).
 */
export const MAX_DISPLAY_NAME_LEN = 64;

/**
 * Why the server refused a frame or request. Clients switch on the code;
 * `message` beside it is for people and may change at any time.
 */
export const ERROR_CODES = [
  'invalid_message',
  'invalid',
  'forbidden',
  'not_found',
  'rate_limited',
  'unavailable',
  'timed_out',
  'request_failed',
] as const;
export type ErrorCode = (typeof ERROR_CODES)[number];

/**
 * A participant's standing in a room, ordered from least to most trusted.
 *
 * One numbering serves every boundary: the wire carries the lowercase name,
 * `room_roles.role` and `invites.role` store the discriminant (only
 * `Member`..`Admin` are ever stored: `User` is the absence of a row and
 * `Owner` is `rooms.owner_id`), and `invite_redemptions.granted_role` records
 * what a redemption granted.
 */
export const ROLES = ['guest', 'user', 'member', 'moderator', 'admin', 'owner'] as const;
export type Role = (typeof ROLES)[number];

/**
 * The reply to one social request, serialized beside the request id as
 * `action` (the variant name) and `data` (the variant's fields).
 */
export interface SocialResponses {
  setChatPreferences: {
    allowPrivateMessages: boolean;
    ignoredParticipantIds: string[];
  };
  changeNickname: {
    nickname: string;
  };
  setChatStyle: {
    chatStyle: ChatStyle;
  };
  removeChatMessage: {
    messageId: string;
    removedAt: string;
  };
  editChatMessage: {
    message: ChatEntry;
  };
  getAttachmentAccess: {
    token: string;
    expiresAt: string;
  };
  getPinnedMessages: {
    messages: ChatEntry[];
  };
  setPinnedMessage: {
    messages: ChatEntry[];
  };
  reactToMessage: {
    messageId: string;
    reactions: ChatReaction[];
  };
  getRoomSnapshot: RoomSnapshot;
  getChatHistory: ChatHistoryPage;
  markChatRead: {
    readMessageId: string | null;
  };
  setRoomHistory: {
    retentionDays: number;
  };
  listRoomBans: {
    bans: BanEntry[];
    hasMore: boolean;
  };
  removeRoomBan: {
    removed: boolean;
  };
  listRoomMembers: {
    members: MemberEntry[];
    hasMore: boolean;
  };
  setMemberRole: {
    updated: boolean;
  };
  reportParticipant: {
    reportId: string;
    status: ReportStatus;
  };
  listRoomReports: {
    reports: ReportEntry[];
    hasMore: boolean;
  };
  resolveRoomReport: {
    reportId: string;
    status: ReportResolution;
  };
  listModerationEvents: {
    events: ModerationEventEntry[];
    hasMore: boolean;
  };
}
export type SocialAction = keyof SocialResponses;
export type SocialResponse<A extends SocialAction = SocialAction> = {
  [K in A]: { type: 'socialResponse'; requestId: string; action: K; data: SocialResponses[K] };
}[A];

/** Client-to-Server messages */
export type ClientMessage =
  | {
      type: 'renewAuthentication';
      requestId: string;
      token: string;
    }
  | {
      type: 'joinRoom';
      roomId: string;
      participantName: string;
      /** Required for password-protected rooms (Admin+ bypass) */
      password?: string;
      /** A guest's chosen look; an account's saved one takes its place. */
      chatStyle?: ChatStyle;
    }
  | { type: 'leaveRoom' }
  | { type: 'getRouterRtpCapabilities' }
  | { type: 'createSendTransport' }
  | { type: 'createRecvTransport' }
  | {
      type: 'replaceRecvTransport';
      transportId: string;
    }
  | {
      type: 'connectTransport';
      transportId: string;
      dtlsParameters: DtlsParameters;
    }
  | {
      type: 'produce';
      transportId: string;
      kind: MediaKind;
      rtpParameters: RtpParameters;
      /** Capture source: "camera", "microphone", "screen" or "screen-audio". */
      source: string;
    }
  | {
      type: 'consume';
      producerId: string;
      rtpCapabilities: RtpCapabilities;
    }
  | {
      type: 'resumeConsumer';
      consumerId: string;
    }
  | {
      type: 'pauseConsumer';
      consumerId: string;
    }
  | {
      type: 'closeConsumer';
      consumerId: string;
    }
  | {
      type: 'closeProducer';
      producerId: string;
    }
  | {
      type: 'pauseProducer';
      producerId: string;
    }
  | {
      type: 'resumeProducer';
      producerId: string;
    }
  | {
      type: 'reconnect';
      participantId: string;
      roomId: string;
      reconnectToken: string;
    }
  | {
      type: 'restartIce';
      transportId: string;
    }
  | {
      type: 'setConsumerPreferredLayers';
      consumerId: string;
      spatialLayer: number;
      temporalLayer?: number;
    }
  | {
      type: 'chatMessage';
      content: string;
      attachmentIds?: string[];
      clientMessageId: string;
      sequence: number;
      /** The retained message this one answers, in the same conversation. */
      replyTo?: string;
    }
  | {
      type: 'privateMessage';
      targetParticipantId: string;
      content: string;
      attachmentIds?: string[];
      clientMessageId: string;
      sequence: number;
      replyTo?: string;
    }
  | ({ type: 'retryChatMessage' } & RetryChatMessage)
  | {
      type: 'getAttachmentAccess';
      requestId: string;
      attachmentId: string;
    }
  | {
      type: 'getChatHistory';
      requestId: string;
      before?: string;
      after?: string;
      around?: string;
      resume?: boolean;
      q?: string;
      limit?: number;
    }
  | {
      type: 'markChatRead';
      requestId: string;
      messageId: string;
    }
  | {
      type: 'setRoomHistory';
      requestId: string;
      retentionDays: number;
    }
  | {
      type: 'setChatPreferences';
      requestId: string;
      allowPrivateMessages: boolean;
      ignoredParticipantIds: string[];
    }
  | {
      type: 'setChatStyle';
      requestId: string;
      chatStyle: ChatStyle;
    }
  | {
      type: 'editChatMessage';
      requestId: string;
      messageId: string;
      content: string;
      expectedRevision: number;
    }
  | {
      type: 'getPinnedMessages';
      requestId: string;
    }
  | {
      type: 'setPinnedMessage';
      requestId: string;
      messageId: string;
      pinned: boolean;
    }
  | {
      type: 'removeChatMessage';
      requestId: string;
      messageId: string;
    }
  | {
      type: 'reactToMessage';
      requestId: string;
      messageId: string;
      emoji: string;
    }
  | {
      type: 'changeNickname';
      requestId: string;
      nickname: string;
    }
  | {
      type: 'getRoomSnapshot';
      requestId: string;
    }
  | {
      type: 'listRoomBans';
      requestId: string;
      offset?: number;
    }
  | {
      type: 'removeRoomBan';
      requestId: string;
      banId: string;
    }
  | {
      type: 'listRoomMembers';
      requestId: string;
      offset?: number;
    }
  | {
      type: 'setMemberRole';
      requestId: string;
      targetUserId: string;
      role: Role;
    }
  | {
      type: 'reportParticipant';
      requestId: string;
      targetParticipantId: string;
      reason: string;
    }
  | {
      type: 'listRoomReports';
      requestId: string;
      offset?: number;
    }
  | {
      type: 'resolveRoomReport';
      requestId: string;
      reportId: string;
      status: ReportResolution;
    }
  | {
      type: 'listModerationEvents';
      requestId: string;
      offset?: number;
    }
  | {
      type: 'typing';
      targetParticipantId?: string;
    }
  | {
      type: 'closeCam';
      requestId: string;
      targetParticipantId: string;
    }
  | {
      type: 'camBan';
      requestId: string;
      targetParticipantId: string;
      reason?: string;
    }
  | {
      type: 'camUnban';
      requestId: string;
      targetParticipantId: string;
    }
  | {
      type: 'textMute';
      requestId: string;
      targetParticipantId: string;
    }
  | {
      type: 'textUnmute';
      requestId: string;
      targetParticipantId: string;
    }
  | {
      type: 'kick';
      requestId: string;
      targetParticipantId: string;
      reason?: string;
      reportId?: string;
    }
  | {
      type: 'ban';
      requestId: string;
      targetParticipantId: string;
      reason?: string;
      duration?: number;
      reportId?: string;
    }
  | {
      type: 'unban';
      requestId: string;
      targetUserId: string;
    }
  | {
      type: 'setRole';
      requestId: string;
      targetParticipantId: string;
      role: Role;
    }
  | {
      type: 'requestVoice';
      requestId: string;
    }
  | ({
      type: 'updateRoomSettings';
      requestId: string;
    } & SettingsPatch)
  | {
      type: 'setTopic';
      requestId: string;
      topic: string;
    }
  | {
      type: 'admitFromLobby';
      requestId: string;
      targetParticipantId: string;
    }
  | {
      type: 'denyFromLobby';
      requestId: string;
      targetParticipantId: string;
    };

/** Server-to-Client messages */
export type ServerMessage =
  | {
      type: 'roomJoined';
      requestId?: string;
      participantId: string;
      participants: ParticipantInfo[];
      reconnectToken: string;
      yourRole: Role;
      /** The name the room knows this participant by; a guest's may carry a number. */
      yourName: string;
      /** This participant's look: an account's saved one, or the guest's. */
      yourChatStyle: ChatStyle;
      roomSettings?: RoomSettingsView;
    }
  | {
      type: 'authenticationRenewed';
      requestId: string;
      expiresAt: number;
    }
  | {
      type: 'authenticationRenewalFailed';
      requestId: string;
    }
  | {
      type: 'authenticationRenewalDeferred';
      requestId: string;
      retryAfterMs: number;
      expiresAt: number;
    }
  | {
      type: 'error';
      requestId?: string;
      code: ErrorCode;
      message: string;
    }
  | { type: 'roomPasswordRequired'; requestId?: string }
  | {
      type: 'roomClosed';
      requestId?: string;
      reason: string;
    }
  | {
      type: 'serverRestarting';
      requestId?: string;
      reason: string;
    }
  | {
      type: 'routerRtpCapabilities';
      requestId?: string;
      rtpCapabilities: RtpCapabilitiesFinalized;
    }
  | {
      type: 'transportCreated';
      requestId?: string;
      transportId: string;
      iceParameters: IceParameters;
      iceCandidates: IceCandidate[];
      dtlsParameters: DtlsParameters;
      iceServers?: IceServerEntry[];
    }
  | {
      type: 'transportConnected';
      requestId?: string;
      transportId: string;
    }
  | {
      type: 'producerCreated';
      requestId?: string;
      producerId: string;
    }
  | {
      type: 'consumerCreated';
      requestId?: string;
      consumerId: string;
      producerId: string;
      kind: MediaKind;
      rtpParameters: RtpParameters;
    }
  | {
      type: 'participantJoined';
      requestId?: string;
      participantId: string;
      participantName: string;
      role: Role;
      authenticated: boolean;
      chatStyle: ChatStyle;
    }
  | {
      type: 'participantLeft';
      requestId?: string;
      participantId: string;
    }
  | {
      type: 'newProducer';
      requestId?: string;
      participantId: string;
      producerId: string;
      kind: MediaKind;
      source: string;
    }
  | {
      type: 'producerClosed';
      requestId?: string;
      producerId: string;
    }
  | {
      type: 'producerPaused';
      requestId?: string;
      producerId: string;
    }
  | {
      type: 'producerResumed';
      requestId?: string;
      producerId: string;
    }
  | {
      type: 'consumerResumed';
      requestId?: string;
      consumerId: string;
    }
  | {
      type: 'consumerPaused';
      requestId?: string;
      consumerId: string;
    }
  | { type: 'mediaControlApplied'; requestId?: string }
  | {
      type: 'roomControlApplied';
      requestId: string;
    }
  | {
      type: 'reconnectResult';
      requestId?: string;
      success: boolean;
      participantId: string;
      reconnectToken?: string;
    }
  | {
      type: 'iceRestarted';
      requestId?: string;
      transportId: string;
      iceParameters: IceParameters;
      iceServers: IceServerEntry[];
    }
  | {
      type: 'connectionStats';
      requestId?: string;
      availableBitrate: number | null;
    }
  | {
      type: 'consumerLayersChanged';
      requestId?: string;
      consumerId: string;
      spatialLayer: number | null;
      temporalLayer: number | null;
    }
  | {
      type: 'chatReceived';
      requestId?: string;
      participantId: string;
      participantName: string;
      content: string;
      attachments?: ChatAttachment[];
      messageId: string;
      clientMessageId: string;
      sentAt: string;
      removedAt?: string;
      revision: number;
      editedAt?: string;
      chatStyle: ChatStyle;
      replyTo?: ChatReplyRef;
    }
  | {
      type: 'messageAck';
      requestId?: string;
      clientMessageId: string;
      message: ChatEntry;
    }
  | {
      type: 'messageRetryResult';
      requestId?: string;
      clientMessageId: string;
      outcome: ChatRetryOutcome;
      reason: ChatRetryReason;
    }
  | {
      type: 'privateMessageReceived';
      requestId?: string;
      message: ChatEntry;
    }
  | SocialResponse
  | {
      type: 'socialError';
      requestId?: string;
      clientMessageId?: string;
      code: ErrorCode;
      message: string;
    }
  | {
      type: 'nicknameChanged';
      requestId?: string;
      participantId: string;
      nickname: string;
    }
  | {
      type: 'chatStyleChanged';
      requestId?: string;
      participantId: string;
      chatStyle: ChatStyle;
    }
  | {
      type: 'participantTyping';
      requestId?: string;
      participantId: string;
      targetParticipantId?: string;
    }
  | {
      type: 'chatMessageEdited';
      requestId?: string;
      message: ChatEntry;
    }
  | {
      type: 'pinnedMessagesChanged';
      requestId?: string;
      messages: ChatEntry[];
    }
  | {
      type: 'chatMessageRemoved';
      requestId?: string;
      messageId: string;
      removedAt: string;
    }
  | {
      type: 'messageReactions';
      requestId?: string;
      messageId: string;
      reactions: ChatReaction[];
    }
  | {
      type: 'activeSpeaker';
      requestId?: string;
      participantId: string;
    }
  | {
      type: 'audioLevels';
      requestId?: string;
      levels: AudioLevelEntry[];
    }
  | {
      type: 'forceClosedProducer';
      requestId?: string;
      producerId: string;
      reason: string;
    }
  | {
      type: 'camBanned';
      requestId?: string;
      participantId: string;
    }
  | {
      type: 'camUnbanned';
      requestId?: string;
      participantId: string;
    }
  | {
      type: 'textMuted';
      requestId?: string;
      participantId: string;
    }
  | {
      type: 'textUnmuted';
      requestId?: string;
      participantId: string;
    }
  | {
      type: 'participantKicked';
      requestId?: string;
      participantId: string;
      reason?: string;
    }
  | {
      type: 'participantBanned';
      requestId?: string;
      participantId: string;
      reason?: string;
    }
  | {
      type: 'roleChanged';
      requestId?: string;
      participantId: string;
      newRole: Role;
      canReadSharedRoomAttachments: boolean;
      grantedBy: string;
    }
  | {
      type: 'voiceRequested';
      requestId?: string;
      participantId: string;
      displayName: string;
    }
  | {
      type: 'roomSettingsChanged';
      requestId?: string;
      settings: RoomSettingsView;
    }
  | {
      type: 'topicChanged';
      requestId?: string;
      topic: string;
      changedBy: string;
    }
  | {
      type: 'lobbyWaiting';
      requestId?: string;
      roomName: string;
      topic?: string;
      participantCount: number;
      moderatorCount: number;
    }
  | {
      type: 'lobbyStatus';
      requestId?: string;
      participantCount: number;
      moderatorCount: number;
    }
  | {
      type: 'lobbyJoin';
      requestId?: string;
      participantId: string;
      displayName: string;
      authenticated: boolean;
    }
  | {
      type: 'lobbyDenied';
      requestId?: string;
      reason?: string;
    }
  | { type: 'lobbyAdmitted'; requestId?: string };

/**
 * Chat preferences that follow an account across devices, in the browser's
 * own shape (`Preferences` in web/src/social-chat.ts, camelCase). Desktop
 * notification consent and the chat look stay where they are decided: the
 * device and the profile.
 */
export interface ChatPreferences {
  allowPrivateMessages: boolean;
  sounds: boolean;
  largeText: boolean;
  timestamps: TimestampFormat;
  ignored: IgnoredPerson[];
}

/**
 * An explicit field intent, never a replacement of a client's stale snapshot.
 * Ignore operations are set/remove rather than toggles, so repeating one is safe.
 */
export interface PreferencePatch {
  allowPrivateMessages?: boolean;
  sounds?: boolean;
  largeText?: boolean;
  timestamps?: TimestampFormat;
  ignore?: IgnoredPerson;
  unignore?: string;
}

export interface AuthResponse {
  /**
   * An opaque access token for `Authorization: Bearer`; clients never read
   * anything from it.
   */
  token: string;
  /** Public handle for conditionally ending this session after the bearer expires. */
  session_id: string;
  /** When the token stops being accepted; refresh before then. */
  expires_at: string;
  user: UserInfo;
}

export interface AccountProfile {
  id: string;
  email: string;
  display_name: string;
  /**
   * A same-origin path naming the current picture by a digest of its content
   * (`profile_avatar_url`), or `null`; never the image bytes themselves.
   */
  avatar_url: string | null;
  bio: string;
  profile_style: ChatStyle;
  recovery_enabled: boolean;
}

export interface PublicProfile {
  id: string;
  display_name: string;
  /**
   * A same-origin path naming the current picture by a digest of its content
   * (`profile_avatar_url`), or `null`; never the image bytes themselves.
   */
  avatar_url: string | null;
  bio: string;
  profile_style: ChatStyle;
}

export interface RoomListItem {
  id: string;
  display_name: string;
  topic: string | null;
  /** `null` when the room's state lock was busy at listing time; never render it as zero. */
  participant_count: number | null;
  password_protected: boolean;
  moderated: boolean;
  /** `null` when the room's state lock was busy at listing time; never render it as zero. */
  broadcaster_count: number | null;
  description: string;
  /**
   * A same-origin path naming the current image by a digest of its content
   * (`room_image_url`), or `null`; never the image bytes themselves.
   */
  image_url: string | null;
  secret: boolean;
  name_style: ChatStyle;
  topic_style: ChatStyle;
}

export interface CreateRoomRequest {
  id: string;
  display_name: string;
  password?: string;
  require_registration?: boolean;
  max_participants?: number;
  max_broadcasters?: number;
  moderated?: boolean;
  secret?: boolean;
  lobby_enabled?: boolean;
  guests_allowed?: boolean;
  guests_can_broadcast?: boolean;
  topic?: string;
}

/** What a moderator asks room administration to do to a live participant. */
export const MODERATION_COMMANDS = ['kick', 'ban'] as const;
export type ModerationCommand = (typeof MODERATION_COMMANDS)[number];

/** A moderator's decision about a participant waiting in the lobby. */
export const LOBBY_ACTIONS = ['admit', 'deny'] as const;
export type LobbyAction = (typeof LOBBY_ACTIONS)[number];

/** The permission a sanction restricts or restores. */
export const SANCTION_KINDS = ['camera', 'chat'] as const;
export type SanctionKind = (typeof SANCTION_KINDS)[number];

export interface BanEntry {
  banId: string;
  displayName: string;
  authenticated: boolean;
  reason?: string;
  expiresAt?: string;
}

export interface ChatEntry {
  messageId: string;
  clientMessageId: string;
  participantId: string;
  participantName: string;
  recipientId?: string;
  recipientName?: string;
  /** True only for a retained conversation between two accounts, across rooms. */
  accountConversation?: boolean;
  content: string;
  attachments?: ChatAttachment[];
  sentAt: string;
  /** Moderator removal erases content while retaining its place in the conversation. */
  removedAt?: string;
  /** Monotonic body revision; removal remains terminal regardless of revision. */
  revision: number;
  editedAt?: string;
  /** The sender's look when they sent it, so history keeps it after they leave. */
  chatStyle: ChatStyle;
  replyTo?: ChatReplyRef;
  reactions?: ChatReaction[];
}

/** One reaction on a message and who added it, oldest first. */
export interface ChatReaction {
  emoji: string;
  participantIds: string[];
}

/**
 * A participant's chosen look. No color means the automatic one every client
 * derives from the participant's name.
 */
export interface ChatStyle {
  color: string | null;
  style: ChatStyleKind;
}

export interface ChatHistoryPage {
  messages: ChatEntry[];
  nextCursor: string | null;
  newerCursor: string | null;
  firstUnreadMessageId: string | null;
  readMessageId: string | null;
  retentionDays: number;
}

export interface MemberEntry {
  userId: string;
  displayName: string;
  role: Role;
  online: boolean;
  authenticated: boolean;
}

/**
 * A moderation history entry as a viewer receives it; only an owner's view
 * carries the target's address.
 */
export type ModerationEventEntry = ModerationEvent & {
  targetIp?: string;
};

export interface ReportEntry {
  reportId: string;
  reporterId: string;
  reporterName: string;
  targetParticipantId: string;
  targetName: string;
  reason: string;
  status: ReportStatus;
  createdAt: string;
  resolvedAt?: string;
  /** The newest history entry that answered this report, if any did. */
  outcome?: ReportOutcome;
}

/** The two ways a moderator closes a report. */
export const REPORT_RESOLUTIONS = ['resolved', 'dismissed'] as const;
export type ReportResolution = (typeof REPORT_RESOLUTIONS)[number];

/** Where a report stands: open until a moderator resolves or dismisses it. */
export const REPORT_STATUSES = ['open', 'resolved', 'dismissed'] as const;
export type ReportStatus = (typeof REPORT_STATUSES)[number];

/**
 * One consistent view of a room for a joining or resuming participant,
 * captured under the room lock and serialized after releasing it.
 */
export interface RoomSnapshot {
  participants: ParticipantInfo[];
  messages: ChatEntry[];
  lobby: SnapshotLobbyEntry[];
  yourRole: Role;
  canReadSharedRoomAttachments: boolean;
  chatSessionId: string;
  roomSettings: RoomSettingsView | null;
  nickname: string;
  allowPrivateMessages: boolean;
  ignoredParticipantIds: string[];
  pausedProducerIds: string[];
  textMuted: boolean;
  camBanned: boolean;
  canChat: boolean;
  localProducerIds: string[];
  canBroadcast: boolean;
}

export interface RetryChatMessage {
  clientMessageId: string;
  sequence: number;
  chatSessionId: string;
  content: string;
  attachmentIds?: string[];
  targetParticipantId?: string;
  replyTo?: string;
}

/**
 * A partial settings change. An omitted field keeps its value; for the
 * ceilings and the password `Some(None)` clears it. The socket and the HTTP
 * administration API carry it, the room manager validates it, and the
 * persistence layer binds only the fields it names.
 */
export interface SettingsPatch {
  moderated?: boolean;
  lobbyEnabled?: boolean;
  guestsAllowed?: boolean;
  guestsCanBroadcast?: boolean;
  maxBroadcasters?: number | null;
  maxParticipants?: number | null;
  allowScreenSharing?: boolean;
  allowChat?: boolean;
  allowVideo?: boolean;
  requireRegistration?: boolean;
  inviteOnly?: boolean;
  pushToTalk?: boolean;
  secret?: boolean;
  password?: string | null;
}

/** Audio level entry for a speaking participant */
export interface AudioLevelEntry {
  participantId: string;
  volume: number;
}

export interface ChatAttachment {
  id: string;
  name: string;
  contentType: string;
  size: number;
}

/**
 * The message a reply answers, quoted by the server when the reply was sent, so
 * the quote survives the original leaving history and cannot be forged.
 */
export interface ChatReplyRef {
  messageId: string;
  participantId: string;
  participantName: string;
  excerpt: string;
}

export const CHAT_RETRY_OUTCOMES = ['unknown'] as const;
export type ChatRetryOutcome = (typeof CHAT_RETRY_OUTCOMES)[number];

export const CHAT_RETRY_REASONS = [
  'session_changed',
  'receipt_expired',
  'sequence_superseded',
  'capacity',
  'conflict',
  'recipient_unconfirmed',
  'storage_unconfirmed',
] as const;
export type ChatRetryReason = (typeof CHAT_RETRY_REASONS)[number];

/** ICE server entry sent to clients */
export interface IceServerEntry {
  urls: string[];
  username?: string;
  credential?: string;
}

/** Participant information for room state */
export interface ParticipantInfo {
  id: string;
  name: string;
  producers: ProducerMetadata[];
  role: Role;
  authenticated: boolean;
  chatStyle: ChatStyle;
}

/**
 * The room settings a client receives: in `roomJoined`, `roomSettingsChanged`
 * and the room snapshot, from room creation and from the administration pages.
 * Every stored setting but the owner, whom participants learn by role, never by
 * account id. An absent limit or topic is omitted rather than `null`.
 */
export interface RoomSettingsView {
  id: string;
  displayName: string;
  passwordProtected: boolean;
  requireRegistration: boolean;
  maxParticipants?: number;
  maxBroadcasters?: number;
  allowScreenSharing: boolean;
  allowChat: boolean;
  allowVideo: boolean;
  moderated: boolean;
  inviteOnly: boolean;
  secret: boolean;
  lobbyEnabled: boolean;
  pushToTalk: boolean;
  guestsAllowed: boolean;
  guestsCanBroadcast: boolean;
  topic?: string;
  nameStyle: ChatStyle;
  topicStyle: ChatStyle;
  historyRetentionDays: number;
}

export interface IgnoredPerson {
  id: string;
  name: string;
}

/** How a viewer sees message times: on hover, or always in one format. */
export const TIMESTAMP_FORMATS = ['hover', 'time', 'time12', 'seconds', 'datetime'] as const;
export type TimestampFormat = (typeof TIMESTAMP_FORMATS)[number];

export interface UserInfo {
  id: string;
  email: string;
  display_name: string;
}

/**
 * How a participant's color shows: a stripe beside their messages, their
 * message text, or their whole bubble.
 */
export const CHAT_STYLE_KINDS = ['accent', 'text', 'bubble'] as const;
export type ChatStyleKind = (typeof CHAT_STYLE_KINDS)[number];

/**
 * One entry of a room's moderation history. The target's address is for the
 * owner only: it is never serialized with the entry, and `to_json` adds it.
 */
export interface ModerationEvent {
  eventId: string;
  action: ModerationAction;
  actorId: string;
  actorName: string;
  targetId: string;
  targetName: string;
  targetAuthenticated: boolean;
  reason?: string;
  expiresAt?: string;
  reportId?: string;
  createdAt: string;
}

export interface ReportOutcome {
  action: string;
  createdAt: string;
}

export interface SnapshotLobbyEntry {
  participantId: string;
  displayName: string;
  authenticated: boolean;
}

/** Producer metadata */
export interface ProducerMetadata {
  id: string;
  kind: MediaKind;
  source: string;
}

/** What a moderator did, as the history stores and serializes it. */
export const MODERATION_ACTIONS = [
  'kick',
  'ban',
  'unban',
  'cam_ban',
  'cam_unban',
  'text_mute',
  'text_unmute',
  'report_resolved',
  'report_dismissed',
  'message_removed',
] as const;
export type ModerationAction = (typeof MODERATION_ACTIONS)[number];

/** The action selects both the outgoing payload and the validated response. */
export interface SocialRequests {
  getAttachmentAccess: {
    attachmentId: string;
  };
  getChatHistory: {
    before?: string;
    after?: string;
    around?: string;
    resume?: boolean;
    q?: string;
    limit?: number;
  };
  markChatRead: {
    messageId: string;
  };
  setRoomHistory: {
    retentionDays: number;
  };
  setChatPreferences: {
    allowPrivateMessages: boolean;
    ignoredParticipantIds: string[];
  };
  setChatStyle: {
    chatStyle: ChatStyle;
  };
  editChatMessage: {
    messageId: string;
    content: string;
    expectedRevision: number;
  };
  getPinnedMessages: undefined;
  setPinnedMessage: {
    messageId: string;
    pinned: boolean;
  };
  removeChatMessage: {
    messageId: string;
  };
  reactToMessage: {
    messageId: string;
    emoji: string;
  };
  changeNickname: {
    nickname: string;
  };
  getRoomSnapshot: undefined;
  listRoomBans: {
    offset?: number;
  };
  removeRoomBan: {
    banId: string;
  };
  listRoomMembers: {
    offset?: number;
  };
  setMemberRole: {
    targetUserId: string;
    role: Role;
  };
  reportParticipant: {
    targetParticipantId: string;
    reason: string;
  };
  listRoomReports: {
    offset?: number;
  };
  resolveRoomReport: {
    reportId: string;
    status: ReportResolution;
  };
  listModerationEvents: {
    offset?: number;
  };
}
export type SocialRequest = {
  [A in SocialAction]: { type: A; requestId: string } & (SocialRequests[A] extends undefined
    ? object
    : SocialRequests[A]);
}[SocialAction];
/** No-payload/page actions may omit data; mutation payloads remain required. */
export type SocialRequestArguments<A extends SocialAction> = {
  [K in A]: SocialRequests[K] extends undefined
    ? [action: K]
    : object extends SocialRequests[K]
      ? [action: K, data?: SocialRequests[K]]
      : [action: K, data: SocialRequests[K]];
}[A];
