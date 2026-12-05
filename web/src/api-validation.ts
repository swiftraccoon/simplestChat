import { ROLES, TIMESTAMP_FORMATS } from './protocol';
import type {
  AccountProfile,
  AuthResponse,
  ChatPreferences,
  ChatStyle,
  IgnoredPerson,
  PublicProfile,
  Role,
  RoomListItem,
  UserInfo,
} from './protocol';
import { CHAT_PALETTE } from './avatar-colors';
import {
  boolean,
  integer,
  list,
  nullable,
  object,
  text,
  record,
  invalid,
  choice,
} from './validation';

/** Public server features; never includes deployment details or credentials. */
export interface ServerCapabilities {
  version: 1;
  accounts: boolean;
  passwordLogin: boolean;
  passkeyLogin: boolean;
  passwordRegistration: 'open' | 'invite' | 'disabled';
  passkeyRegistration: 'open' | 'disabled';
  roomDirectory: boolean;
  roomCreation: boolean;
  adHocRooms: boolean;
}
export const decodeServerCapabilities = object<ServerCapabilities>({
  version: (value) => (value === 1 ? 1 : invalid()),
  accounts: boolean,
  passwordLogin: boolean,
  passkeyLogin: boolean,
  passwordRegistration: choice('open', 'invite', 'disabled'),
  passkeyRegistration: choice('open', 'disabled'),
  roomDirectory: boolean,
  roomCreation: boolean,
  adHocRooms: boolean,
});

/** A sign-in or refresh. The token is opaque: it goes back as a bearer and is
 * never read. Its lifetime is the server's stated `expires_at`. */
export const decodeAuthResponse = object<AuthResponse>({
  token: (value) => boundedText(value, 128),
  session_id: recordId,
  expires_at: timestamp,
  user: object<UserInfo>({ id: filled, email: filled, display_name: filled }),
});

export interface PasskeySettings {
  password_enabled: boolean;
  recovery_enabled: boolean;
  passkeys: { id: string; created_at: string }[];
  maximum: number;
}

export interface AccountSession {
  id: string;
  current: boolean;
  created_at: string;
  refreshed_at: string;
  expires_at: string;
}

export function decodeAccountSessions(value: unknown): AccountSession[] {
  const sessions = list((value: unknown): AccountSession => {
    const entry = exact(value, ['id', 'current', 'created_at', 'refreshed_at', 'expires_at']);
    return {
      id: recordId(entry['id']),
      current: boolean(entry['current']),
      created_at: timestamp(entry['created_at']),
      refreshed_at: timestamp(entry['refreshed_at']),
      expires_at: timestamp(entry['expires_at']),
    };
  })(value);
  if (
    sessions.length > 32 ||
    new Set(sessions.map((session) => session.id)).size !== sessions.length ||
    sessions.filter((session) => session.current).length !== 1
  )
    invalid();
  return sessions;
}
export type PasskeyOperation =
  { action: 'add' } | { action: 'remove' | 'replace'; id: string } | { action: 'recovery_key' };
export type PasskeyActionResponse =
  | { kind: 'authenticate' | 'register'; ceremony_id: string; options: Record<string, unknown> }
  | {
      kind: 'replace_registration';
      ceremony_id: string;
      options: Record<string, unknown>;
      recovery_key: string;
    }
  | { kind: 'recovery_key'; recovery_key: string }
  | { kind: 'removed' | 'added' | 'replaced' };

function exact(value: unknown, keys: string[]): Record<string, unknown> {
  const result = record(value);
  if (Object.keys(result).some((key) => !keys.includes(key))) invalid();
  return result;
}
function boundedText(value: unknown, maximum: number): string {
  const result = text(value);
  return result.length > 0 && result.length <= maximum ? result : invalid();
}
function filled(value: unknown): string {
  const result = text(value);
  return result ? result : invalid();
}
/** An RFC 3339 instant as the server writes it. */
function timestamp(value: unknown): string {
  const result = boundedText(value, 40);
  if (
    !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,9})?(?:Z|[+-]\d{2}:\d{2})$/.test(result) ||
    !Number.isFinite(Date.parse(result))
  )
    invalid();
  return result;
}
function recordId(value: unknown): string {
  const result = text(value);
  return /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(result)
    ? result
    : invalid();
}
export function decodePasskeySettings(value: unknown): PasskeySettings {
  const result = exact(value, ['password_enabled', 'recovery_enabled', 'passkeys', 'maximum']);
  const maximum = integer(10, 1)(result['maximum']);
  const passkeys = list((entry: unknown) => {
    const key = exact(entry, ['id', 'created_at']);
    return { id: recordId(key['id']), created_at: timestamp(key['created_at']) };
  })(result['passkeys']);
  if (passkeys.length > maximum || new Set(passkeys.map((key) => key.id)).size !== passkeys.length)
    invalid();
  return {
    password_enabled: boolean(result['password_enabled']),
    recovery_enabled: boolean(result['recovery_enabled']),
    passkeys,
    maximum,
  };
}
export function decodePasskeyAction(value: unknown): PasskeyActionResponse {
  const result = record(value);
  const kind = result['kind'];
  if (kind === 'added' || kind === 'removed' || kind === 'replaced') {
    exact(value, ['kind']);
    return { kind };
  }
  if (kind === 'recovery_key') {
    exact(value, ['kind', 'recovery_key']);
    return { kind, recovery_key: boundedText(result['recovery_key'], 256) };
  }
  if (kind === 'replace_registration') {
    exact(value, ['kind', 'ceremony_id', 'options', 'recovery_key']);
    const options = exact(result['options'], ['publicKey']);
    record(options['publicKey']);
    return {
      kind,
      ceremony_id: boundedText(result['ceremony_id'], 256),
      options,
      recovery_key: boundedText(result['recovery_key'], 256),
    };
  }
  if (kind === 'authenticate' || kind === 'register') {
    exact(value, ['kind', 'ceremony_id', 'options']);
    const options = exact(result['options'], ['publicKey', 'mediation']);
    record(options['publicKey']);
    return { kind, ceremony_id: boundedText(result['ceremony_id'], 256), options };
  }
  return invalid();
}

/** Public appearance is limited to the shared readable palette and three treatments. */
export const decodeAppearance = object<ChatStyle>({
  color: nullable((value) => {
    const color = text(value);
    return Object.prototype.hasOwnProperty.call(CHAT_PALETTE, color) ? color : invalid();
  }),
  style: choice('accent', 'text', 'bubble'),
});

/** A profile's picture: the same-origin route that names it by a content digest
 * (src/auth/account.rs `profile_avatar_url`), never the image bytes. */
export const PROFILE_AVATAR_PATH = /^\/api\/auth\/profiles\/[0-9a-f-]{36}\/avatar\?v=[0-9a-f]{16}$/;

const profileFields = {
  id: text,
  display_name: text,
  avatar_url: nullable((value) => {
    const path = text(value);
    return PROFILE_AVATAR_PATH.test(path) ? path : invalid();
  }),
  bio: text,
  profile_style: decodeAppearance,
};
export const decodePublicProfile = object<PublicProfile>(profileFields);
export const decodeAccountProfile = object<AccountProfile>({
  ...profileFields,
  email: text,
  recovery_enabled: boolean,
});
export const decodeRecoveryKey = object<{ recovery_key: string }>({ recovery_key: text });

/** An account's chat preferences as the server keeps them (src/auth/account.rs `ChatPreferences`). */
export const decodeChatPreferences = object<ChatPreferences>({
  allowPrivateMessages: boolean,
  sounds: boolean,
  largeText: boolean,
  timestamps: choice(...TIMESTAMP_FORMATS),
  ignored: list(object<IgnoredPerson>({ id: text, name: text })),
});

/** These fields are all serialized by src/room/api.rs, including nullable fields. */
const roomListItemFields = {
  id: text,
  display_name: text,
  topic: nullable(text),
  participant_count: nullable(integer()),
  password_protected: boolean,
  moderated: boolean,
  broadcaster_count: nullable(integer()),
  description: text,
  image_url: nullable(text),
  secret: boolean,
  name_style: decodeAppearance,
  topic_style: decodeAppearance,
};
export const decodeRoomListItem = object<RoomListItem>(roomListItemFields);
export const decodeRoomDirectory = list(decodeRoomListItem);

/** Invitations (src/auth/invites.rs, src/room/invites.rs) and the rooms an account belongs to. */
export interface RegistrationInvite {
  id: string;
  uses_left: number;
  expires_at: string;
  created_at: string;
}
export interface RoomInvite extends RegistrationInvite {
  role: Role;
}
export interface CreatedRegistrationInvite extends RegistrationInvite {
  code: string;
}
export interface CreatedRoomInvite extends RoomInvite {
  code: string;
}
export interface InviteRedemption {
  room_id: string;
  display_name: string;
  role: Role;
}
export interface MembershipItem extends RoomListItem {
  role: Role;
}
const inviteFields = { id: text, uses_left: integer(), expires_at: text, created_at: text };
export const decodeRegistrationInvite = object<RegistrationInvite>(inviteFields);
export const decodeRegistrationInvites = list(decodeRegistrationInvite);
const role = choice(...ROLES);
export const decodeRoomInvite = object<RoomInvite>({ ...inviteFields, role });
export const decodeRoomInvites = list(decodeRoomInvite);
export const decodeCreatedRegistrationInvite = object<CreatedRegistrationInvite>({
  ...inviteFields,
  code: text,
});
export const decodeCreatedRoomInvite = object<CreatedRoomInvite>({
  ...inviteFields,
  role,
  code: text,
});
export const decodeInviteRedemption = object<InviteRedemption>({
  room_id: text,
  display_name: text,
  role,
});
export interface MembershipPage {
  items: MembershipItem[];
  next_cursor: string | null;
}
const decodeMembershipItems = list(object<MembershipItem>({ ...roomListItemFields, role }));
export const decodeMemberships = object<MembershipPage>({
  items: decodeMembershipItems,
  next_cursor: nullable(text),
});

/** A single-use WebSocket upgrade credential, never a reusable access token. */
export const decodeWebSocketTicket = object<{ ticket: string; expires_in: number }>({
  ticket: (value) => {
    const result = text(value);
    return /^[A-Za-z0-9_-]{43}$/.test(result) ? result : invalid();
  },
  expires_in: integer(30, 1),
});
