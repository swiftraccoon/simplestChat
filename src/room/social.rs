//! Room-session chat and owner/moderator community tools.
//! Private text stays out of reports and logs; account PM retention lives in `history`.
use super::*;
use crate::ids::{MessageId, ParticipantId, RoomId, UserId};
use crate::limits::Budget;
use crate::room::moderation::{
    Actor, MAX_MODERATION_EVENTS, ModerationAction, ModerationEvent, ModerationTargetId,
    ReportStatus, Target, record_event,
};
use crate::signaling::protocol::{
    BanEntry, ChatEntry, ChatReaction, ChatReplyRef, ChatRetryOutcome, ChatRetryReason, ChatStyle,
    ChatStyleKind, ClientMessage, MemberEntry, ModerationEventView, REACTIONS, ReportEntry,
    ReportOutcome, RoomSnapshot, SnapshotLobbyEntry, SocialResponse, valid_correlation_id,
};
use hand_off::{Released, release};
use uuid::Uuid;

const HISTORY_MESSAGES: usize = 300;
/// Reaction records one message keeps, so a popular message stays within budget.
const MESSAGE_REACTIONS: usize = 64;
/// Characters a reply quotes from the message it answers.
const REPLY_EXCERPT_CHARS: usize = 140;
const HISTORY_BYTES: usize = 256 * 1024;
const MAX_IGNORED: usize = 100;
const MAX_REPORTS: u32 = 500;
const MAX_RUNTIME_BANS: usize = 2000;
/// History entries an unpersisted room keeps in memory.
const MAX_RUNTIME_MODERATION_EVENTS: usize = 200;
const PAGE_SIZE: usize = 100;
/// One typing notice per sender per conversation this often, at most.
const TYPING_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
const CHAT_RECEIPT_TTL: std::time::Duration = std::time::Duration::from_secs(300);
const CHAT_RECEIPTS: usize = 512;
const CHAT_RECEIPT_BYTES: usize = 512 * 1024;
const CHAT_RECEIPTS_PER_MEMBER: usize = 128;
const MAX_CHAT_SEQUENCE: u64 = 9_007_199_254_740_991;

#[derive(Clone)]
pub(crate) struct ParticipantSocial {
    pub(super) connected: bool,
    chat_session_id: Uuid,
    chat_high_water: u64,
    joined_sequence: u64,
    allow_private_messages: bool,
    ignored: HashSet<ParticipantId>,
    guest_ignored: HashSet<ParticipantId>,
    last_typing: Option<std::time::Instant>,
}

mod chat_history;
mod members;
mod preferences;
mod reports;
#[cfg(test)]
#[path = "social_tests.rs"]
mod tests;
impl ParticipantSocial {
    /// Account policy is authoritative; temporary guest identities remain owned
    /// by this membership and cannot be used to smuggle an ignored account in.
    pub(crate) fn apply_account_preferences(
        &mut self,
        preferences: &crate::auth::account::ChatPreferences,
    ) {
        self.allow_private_messages = preferences.allow_private_messages;
        self.ignored = preferences
            .ignored
            .iter()
            .filter_map(|person| person.id.parse().ok())
            .collect();
        self.ignored.extend(self.guest_ignored.iter().cloned());
    }

    pub(super) fn accepts_inbox_from(&self, sender: &ParticipantId) -> bool {
        self.connected && self.allow_private_messages && !self.ignored.contains(sender)
    }
    pub(crate) fn new(joined_sequence: u64) -> Self {
        Self {
            connected: true,
            chat_session_id: Uuid::new_v4(),
            chat_high_water: 0,
            joined_sequence,
            allow_private_messages: true,
            ignored: HashSet::new(),
            guest_ignored: HashSet::new(),
            last_typing: None,
        }
    }
}

struct HistoryEntry {
    sequence: u64,
    sender_session: Uuid,
    recipient_session: Option<Uuid>,
    sender_authenticated: bool,
    message: ChatEntry,
    /// Serialized size counted against `HISTORY_BYTES`; reactions change it.
    bytes: usize,
}

struct ChatReceipt {
    sender_session: Uuid,
    sequence: u64,
    accepted_at: std::time::Instant,
    bytes: usize,
    message: ChatEntry,
}

struct PreparedChat {
    message: ChatEntry,
    attachment_ids: Vec<Uuid>,
    sender_session: Uuid,
    sender_authenticated: bool,
    recipient: Option<(String, Uuid, mpsc::Sender<crate::OutboundJson>)>,
    sequence: u64,
    receipt_bytes: usize,
    now: std::time::Instant,
    persist: bool,
    durable: bool,
}

struct ChatAttempt {
    content: String,
    attachment_ids: Vec<Uuid>,
    client_message_id: String,
    recipient_id: Option<ParticipantId>,
    sequence: u64,
    retry_session: Option<String>,
    reply_to: Option<MessageId>,
}

const REPORT_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(30);

/// Cooldown identity for abuse reports: the account for signed-in members,
/// the canonical guest address otherwise. A session-scoped cooldown reset on
/// every rejoin and let one identity fill the room's report capacity.
pub(crate) fn reporter_key(participant: &Participant) -> String {
    if participant.authenticated {
        format!("user:{}", participant.id)
    } else if let Some(ip) = participant.ip {
        format!("ip:{ip}")
    } else {
        format!("session:{}", participant.id)
    }
}

#[derive(Default)]
pub(crate) struct RoomSocial {
    pub(crate) next_sequence: u64,
    report_cooldowns: HashMap<String, std::time::Instant>,
    history: VecDeque<HistoryEntry>,
    history_bytes: usize,
    pins: Vec<ChatEntry>,
    receipts: VecDeque<ChatReceipt>,
    receipt_bytes: usize,
    bans: HashMap<String, RuntimeBan>,
    reports: VecDeque<ReportEntry>,
    moderation_events: VecDeque<ModerationEvent>,
}

struct RuntimeBan {
    entry: BanEntry,
    participant_ids: Vec<ParticipantId>,
    guest_ip: Option<IpAddr>,
    expiry: Option<std::time::Instant>,
}

/// An account's saved chat look, or `None` for an unknown account. A color the
/// palette has since dropped falls back to the automatic one.
pub(crate) async fn load_chat_style(
    pool: &sqlx::PgPool,
    user: Uuid,
) -> Result<Option<ChatStyle>, sqlx::Error> {
    let row: Option<(Option<String>, String)> =
        sqlx::query_as("SELECT chat_color, chat_style FROM users WHERE id = $1")
            .bind(user)
            .fetch_optional(pool)
            .await?;
    Ok(row.map(|(color, style)| {
        let style = ChatStyleKind::named(&style).unwrap_or_default();
        ChatStyle { color, style }
            .validated()
            .unwrap_or(ChatStyle { color: None, style })
    }))
}

async fn save_chat_style(
    pool: &sqlx::PgPool,
    user: Uuid,
    style: &ChatStyle,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE users SET chat_color = $2, chat_style = $3, updated_at = now() WHERE id = $1",
    )
    .bind(user)
    .bind(style.color.as_deref())
    .bind(style.style.as_str())
    .execute(pool)
    .await?;
    Ok(())
}

/// Which room-wide budget a social request must reserve before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SocialBudget {
    None,
    ChatBroadcast,
    AdminMutation,
}

impl ClientMessage {
    /// Read-only queries and self-scoped preferences never draw on a room-wide
    /// window, so ordinary members cannot starve moderation or public chat.
    /// A nickname change fans out like a chat message; durable moderation
    /// writes share the administration window with kick, ban and settings.
    pub(crate) fn social_budget(&self) -> SocialBudget {
        match self {
            Self::GetRoomSnapshot { .. }
            | Self::GetAttachmentAccess { .. }
            | Self::GetPinnedMessages { .. }
            | Self::GetChatHistory { .. }
            | Self::MarkChatRead { .. }
            | Self::ListRoomBans { .. }
            | Self::ListRoomMembers { .. }
            | Self::ListRoomReports { .. }
            | Self::ListModerationEvents { .. }
            | Self::SetChatPreferences { .. } => SocialBudget::None,
            Self::ChangeNickname { .. }
            | Self::SetChatStyle { .. }
            | Self::ReactToMessage { .. }
            | Self::EditChatMessage { .. } => SocialBudget::ChatBroadcast,
            _ => SocialBudget::AdminMutation,
        }
    }

    pub(crate) fn social_request(&self) -> Option<(&str, &'static str)> {
        match self {
            Self::SetChatPreferences { request_id, .. } => Some((request_id, "setChatPreferences")),
            Self::GetAttachmentAccess { request_id, .. } => {
                Some((request_id, "getAttachmentAccess"))
            }
            Self::ChangeNickname { request_id, .. } => Some((request_id, "changeNickname")),
            Self::SetChatStyle { request_id, .. } => Some((request_id, "setChatStyle")),
            Self::EditChatMessage { request_id, .. } => Some((request_id, "editChatMessage")),
            Self::GetPinnedMessages { request_id } => Some((request_id, "getPinnedMessages")),
            Self::SetPinnedMessage { request_id, .. } => Some((request_id, "setPinnedMessage")),
            Self::RemoveChatMessage { request_id, .. } => Some((request_id, "removeChatMessage")),
            Self::ReactToMessage { request_id, .. } => Some((request_id, "reactToMessage")),
            Self::GetRoomSnapshot { request_id } => Some((request_id, "getRoomSnapshot")),
            Self::GetChatHistory { request_id, .. } => Some((request_id, "getChatHistory")),
            Self::MarkChatRead { request_id, .. } => Some((request_id, "markChatRead")),
            Self::SetRoomHistory { request_id, .. } => Some((request_id, "setRoomHistory")),
            Self::ListRoomBans { request_id, .. } => Some((request_id, "listRoomBans")),
            Self::RemoveRoomBan { request_id, .. } => Some((request_id, "removeRoomBan")),
            Self::ListRoomMembers { request_id, .. } => Some((request_id, "listRoomMembers")),
            Self::SetMemberRole { request_id, .. } => Some((request_id, "setMemberRole")),
            Self::ReportParticipant { request_id, .. } => Some((request_id, "reportParticipant")),
            Self::ListRoomReports { request_id, .. } => Some((request_id, "listRoomReports")),
            Self::ResolveRoomReport { request_id, .. } => Some((request_id, "resolveRoomReport")),
            Self::ListModerationEvents { request_id, .. } => {
                Some((request_id, "listModerationEvents"))
            }
            _ => None,
        }
    }
}

/// One outbound frame. Server messages always serialize; were one not to, the
/// failure would be the server's own, never the client's.
fn encode(message: &ServerMessage) -> Result<crate::OutboundJson, RoomError> {
    serde_json::to_string(message)
        .map(crate::OutboundJson::from)
        .map_err(|error| RoomError::Internal(error.into()))
}

/// The bytes a confirmation receipt holds for `message`.
fn receipt_size(message: &ChatEntry) -> Result<usize, RoomError> {
    serde_json::to_vec(message)
        .map(|bytes| bytes.len())
        .map_err(|error| RoomError::Internal(error.into()))
}

fn send(
    metrics: &ServerMetrics,
    sender: &mpsc::Sender<crate::OutboundJson>,
    message: &ServerMessage,
) -> Result<(), RoomError> {
    try_send_essential(metrics, sender, encode(message)?)
        .map_err(|_| Refusal::RateLimited("Connection is busy; please retry".into()).into())
}

/// A refusal answers the attempt with its own code and text. An uncertain
/// commit is not a rejected send. Its owned room was quarantined already;
/// preserve the client's unconfirmed attempt instead of inviting a new ID. A
/// definite database failure answers `unavailable`. Every failure but a
/// refusal is logged with its detail.
fn chat_persistence_failure(
    metrics: &ServerMetrics,
    sender: &mpsc::Sender<crate::OutboundJson>,
    room_id: &RoomId,
    client_message_id: &str,
    error: RoomError,
) -> Result<(), RoomError> {
    if let RoomError::Refused(refusal) = error {
        return Err(refusal.into());
    }
    warn!(room = %room_id.log_handle(), %error, "Chat message save failed");
    if let RoomError::Database(error) = &error {
        crate::db::record_error(error);
    }
    if control::persistence_is_indeterminate(&error) {
        let _ = send(
            metrics,
            sender,
            &ServerMessage::MessageRetryResult {
                client_message_id: client_message_id.to_owned(),
                outcome: ChatRetryOutcome::Unknown,
                reason: ChatRetryReason::StorageUnconfirmed,
            },
        );
        Ok(())
    } else if matches!(error, RoomError::Database(_)) {
        Err(Refusal::Unavailable("Message could not be saved; try again".into()).into())
    } else {
        Err(Refusal::Internal("Message could not be saved; try again".into()).into())
    }
}

fn acknowledge_chat(
    metrics: &ServerMetrics,
    sender: &mpsc::Sender<crate::OutboundJson>,
    message: ChatEntry,
) -> Result<(), RoomError> {
    let json = encode(&ServerMessage::MessageAck {
        client_message_id: message.client_message_id.clone(),
        message,
    })?;
    // Acceptance already happened. Queue rejection is counted, but must not
    // become a SocialError claiming the message failed. The sender retains an
    // unconfirmed attempt and can reconcile its receipt after reconnecting.
    let _ = try_send_essential(metrics, sender, json);
    Ok(())
}
fn page_offset(offset: Option<u32>) -> Result<usize, RoomError> {
    let offset = offset.unwrap_or(0) as usize;
    if offset > 10_000 {
        return Err(Refusal::Invalid("Invalid page".into()).into());
    }
    Ok(offset)
}
fn require_role(actual: roles::Role, required: roles::Role) -> Result<(), RoomError> {
    if actual < required {
        return Err(Refusal::Forbidden("This action requires a room moderator".into()).into());
    }
    Ok(())
}
fn visible(entry: &HistoryEntry, viewer: &Participant) -> bool {
    if entry.sequence < viewer.social.joined_sequence {
        return false;
    }
    if entry.message.recipient_id.is_some() {
        entry.sender_session == viewer.media_session_id
            || entry.recipient_session == Some(viewer.media_session_id)
    } else {
        !viewer
            .social
            .ignored
            .contains(&entry.message.participant_id)
    }
}
fn can_read_files(
    persisted: bool,
    viewer: &Participant,
    author: ParticipantId,
    recipient: Option<ParticipantId>,
) -> bool {
    if viewer.id == author {
        return viewer.authenticated;
    }
    match recipient {
        Some(peer) => peer == viewer.id && viewer.authenticated,
        None => viewer
            .role
            .can_read_shared_room_attachments(persisted, viewer.authenticated),
    }
}

fn message_for_viewer(mut message: ChatEntry, persisted: bool, viewer: &Participant) -> ChatEntry {
    if !can_read_files(
        persisted,
        viewer,
        message.participant_id,
        message.recipient_id,
    ) {
        message.attachments.clear();
    }
    message
}

/// Serialize a room chat event once for each distinct audience.
struct ChatEvent {
    full: crate::OutboundJson,
    text_only: crate::OutboundJson,
}

impl ChatEvent {
    fn new(
        message: &ChatEntry,
        build: impl Fn(ChatEntry) -> ServerMessage,
    ) -> Result<Self, RoomError> {
        let full = encode(&build(message.clone()))?;
        let text_only = if message.attachments.is_empty() {
            full.clone()
        } else {
            let mut text = message.clone();
            text.attachments.clear();
            encode(&build(text))?
        };
        Ok(Self { full, text_only })
    }

    fn for_viewer(&self, can_read_files: bool) -> crate::OutboundJson {
        if can_read_files {
            self.full.clone()
        } else {
            self.text_only.clone()
        }
    }
}

fn replied_to(message: &ChatEntry) -> Option<MessageId> {
    message.reply_to.as_ref().map(|reply| reply.message_id)
}
/// Erase message text and references without retaining a second hidden copy.
pub(super) fn redact_message(
    message: &mut ChatEntry,
    message_id: &MessageId,
    removed_at: chrono::DateTime<chrono::Utc>,
) {
    if message.recipient_id.is_some() {
        return;
    }
    if message.message_id == *message_id {
        message.content.clear();
        message.attachments.clear();
        message.reply_to = None;
        message.reactions.clear();
        message.removed_at = Some(removed_at);
    } else if let Some(reply) = &mut message.reply_to
        && reply.message_id == *message_id
    {
        reply.excerpt = "Message removed".to_owned();
    }
}
/// Quotes the retained message a reply answers. The replier must be able to see it,
/// and it must belong to the same conversation: public with public, or the same pair.
fn quote_reply(
    history: &VecDeque<HistoryEntry>,
    sender: &Participant,
    recipient_id: Option<&ParticipantId>,
    message_id: &MessageId,
) -> Result<ChatReplyRef, RoomError> {
    let original = history
        .iter()
        .rev()
        .find(|entry| entry.message.message_id == *message_id && visible(entry, sender))
        .ok_or_else(|| {
            Refusal::NotFound("That message is no longer available to reply to".into())
        })?;
    reply_reference(&original.message, sender, recipient_id)
}

/// A saved public row is readable by every currently admitted, non-ignoring
/// viewer, even when the row predates their runtime replay membership.
fn saved_public_reply(
    message: &ChatEntry,
    sender: &Participant,
) -> Result<ChatReplyRef, RoomError> {
    if message.recipient_id.is_some() || sender.social.ignored.contains(&message.participant_id) {
        return Err(
            Refusal::NotFound("That message is no longer available to reply to".into()).into(),
        );
    }
    reply_reference(message, sender, None)
}

fn reply_reference(
    message: &ChatEntry,
    sender: &Participant,
    recipient_id: Option<&ParticipantId>,
) -> Result<ChatReplyRef, RoomError> {
    if message.removed_at.is_some() {
        return Err(Refusal::NotFound("That message has been removed".into()).into());
    }
    let same_conversation = match (recipient_id, message.recipient_id.as_ref()) {
        (None, None) => true,
        (Some(to), Some(other)) => {
            let pair = [&message.participant_id, other];
            pair.contains(&to) && pair.contains(&&sender.id)
        }
        _ => false,
    };
    if !same_conversation {
        return Err(Refusal::Invalid(
            "Reply within the conversation the message belongs to".into(),
        )
        .into());
    }
    let flat = message
        .content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = flat.chars();
    let head: String = chars.by_ref().take(REPLY_EXCERPT_CHARS).collect();
    let excerpt = if chars.next().is_some() {
        format!("{}…", head.trim_end())
    } else {
        head
    };
    Ok(ChatReplyRef {
        message_id: message.message_id,
        participant_id: message.participant_id,
        participant_name: message.participant_name.clone(),
        excerpt,
    })
}
/// Adds `participant_id`'s reaction to a retained message it can see, or takes it
/// back, and tells everyone who can see the message, the reactor included.
fn prepare_reaction(
    room: &Room,
    participant_id: &ParticipantId,
    message_id: &MessageId,
    emoji: &str,
) -> Result<Vec<ChatReaction>, RoomError> {
    let actor = room
        .participants
        .get(participant_id)
        .ok_or_else(|| Refusal::NotFound("Participant not found".into()))?;
    let index = room
        .social
        .history
        .iter()
        .position(|entry| entry.message.message_id == *message_id && visible(entry, actor))
        .ok_or_else(|| Refusal::NotFound("That message is no longer available".into()))?;
    if room.social.history[index].message.removed_at.is_some() {
        return Err(Refusal::NotFound("That message has been removed".into()).into());
    }
    toggle_reactions(
        &room.social.history[index].message.reactions,
        participant_id,
        emoji,
    )
    .map_err(|message| Refusal::Invalid(message.into()).into())
}

/// Shared by the runtime and transaction-locked saved-message paths. The
/// caller owns target visibility; this function enforces the bounded palette.
pub(super) fn toggle_reactions(
    current: &[ChatReaction],
    participant_id: &ParticipantId,
    emoji: &str,
) -> std::result::Result<Vec<ChatReaction>, &'static str> {
    if !REACTIONS.contains(&emoji) {
        return Err("Choose one of the offered reactions");
    }
    let reactor = participant_id.to_owned();
    let mut reactions = current.to_vec();
    match reactions
        .iter()
        .position(|reaction| reaction.emoji == emoji)
    {
        Some(at) if reactions[at].participant_ids.contains(&reactor) => {
            reactions[at].participant_ids.retain(|id| *id != reactor);
            if reactions[at].participant_ids.is_empty() {
                reactions.remove(at);
            }
        }
        found => {
            let total: usize = reactions.iter().map(|r| r.participant_ids.len()).sum();
            if total >= MESSAGE_REACTIONS {
                return Err("This message has all the reactions it can hold");
            }
            match found {
                Some(at) => reactions[at].participant_ids.push(reactor),
                None => reactions.push(ChatReaction {
                    emoji: emoji.to_string(),
                    participant_ids: vec![reactor],
                }),
            }
        }
    }
    Ok(reactions)
}

/// HTTP retries express the desired presence, so losing a response cannot
/// toggle the same reaction off again.
pub(super) fn set_reaction(
    current: &[ChatReaction],
    participant_id: &ParticipantId,
    emoji: &str,
    present: bool,
) -> std::result::Result<Vec<ChatReaction>, &'static str> {
    if !REACTIONS.contains(&emoji) {
        return Err("Choose one of the offered reactions");
    }
    let existing = current.iter().any(|reaction| {
        reaction.emoji == emoji
            && reaction
                .participant_ids
                .iter()
                .any(|id| id == participant_id)
    });
    if existing == present {
        Ok(current.to_vec())
    } else {
        toggle_reactions(current, participant_id, emoji)
    }
}

/// Saved reaction completion does not insert an old message into bounded replay.
/// Public history access also permits pre-join viewers to observe its changes.
fn publish_saved_reaction(room: &mut Room, message: &ChatEntry) -> Result<(), RoomError> {
    if message.recipient_id.is_some() || message.removed_at.is_some() {
        return Err(Refusal::Unavailable("Public message unavailable".into()).into());
    }
    if let Some(index) = room.social.history.iter().position(|entry| {
        entry.message.message_id == message.message_id && entry.message.removed_at.is_none()
    }) {
        room.social.history[index]
            .message
            .reactions
            .clone_from(&message.reactions);
        room.social.recount(index);
    }
    for pin in &mut room.social.pins {
        if pin.message_id == message.message_id && pin.removed_at.is_none() {
            pin.reactions.clone_from(&message.reactions);
        }
    }
    let event = encode(&ServerMessage::MessageReactions {
        message_id: message.message_id,
        reactions: message.reactions.clone(),
    })?;
    for viewer in room.participants.values().filter(|viewer| {
        viewer.social.connected && !viewer.social.ignored.contains(&message.participant_id)
    }) {
        let _ = try_send_essential(&room.metrics, &viewer.sender, event.clone());
    }
    Ok(())
}

fn publish_reaction(
    room: &mut Room,
    message_id: &MessageId,
    reactions: Vec<ChatReaction>,
) -> Result<Vec<ChatReaction>, RoomError> {
    // Ephemeral chat can trim replay while a saved reaction waits for SQL.
    // Resolve the identity again instead of applying it to the old slot.
    let index = room
        .social
        .history
        .iter()
        .position(|entry| entry.message.message_id == *message_id)
        .ok_or_else(|| Refusal::NotFound("That message is no longer available".into()))?;
    if room.social.history[index].message.removed_at.is_some() {
        return Err(Refusal::NotFound("That message has been removed".into()).into());
    }
    room.social.history[index].message.reactions = reactions.clone();
    let event = encode(&ServerMessage::MessageReactions {
        message_id: *message_id,
        reactions: reactions.clone(),
    })?;
    let entry = &room.social.history[index];
    for viewer in room.participants.values().filter(|p| visible(entry, p)) {
        let _ = try_send_essential(&room.metrics, &viewer.sender, event.clone());
    }
    room.social.recount(index);
    Ok(reactions)
}
#[cfg(test)]
fn react_to_message(
    room: &mut Room,
    participant_id: &ParticipantId,
    message_id: &MessageId,
    emoji: &str,
) -> Result<Vec<ChatReaction>, RoomError> {
    let reactions = prepare_reaction(room, participant_id, message_id, emoji)?;
    publish_reaction(room, message_id, reactions)
}

fn prepare_edit(
    room: &Room,
    actor: &Participant,
    message_id: &MessageId,
    request: &history::EditRequest,
) -> Result<Option<ChatEntry>, RoomError> {
    if room.settings.as_ref().is_some_and(|s| !s.allow_chat)
        || !moderation::can_chat(
            &actor.punitive,
            actor.role,
            room.settings.as_ref().is_some_and(|s| s.moderated),
        )
    {
        return Err(Refusal::Forbidden("You are not allowed to chat".into()).into());
    }
    let Some(entry) = room
        .social
        .history
        .iter()
        .find(|entry| entry.message.message_id == *message_id)
    else {
        return Ok(None);
    };
    if entry.message.participant_id != actor.id
        || (!actor.authenticated && entry.sender_session != actor.media_session_id)
        || (entry.message.recipient_id.is_some() && !visible(entry, actor))
    {
        return Err(Refusal::Forbidden("Only the author can edit this message".into()).into());
    }
    if let Some(peer) = &entry.message.recipient_id {
        let recipient = room
            .participants
            .get(peer)
            .ok_or_else(|| Refusal::Forbidden("Edit this saved conversation in Messages".into()))?;
        if !can_private_message(actor, recipient) {
            return Err(Refusal::Unavailable("Private message unavailable".into()).into());
        }
    }
    let mut edited = entry.message.clone();
    history::apply_edit(&mut edited, request)
        .map_err(|message| Refusal::Invalid(message.into()))?;
    Ok(Some(edited))
}

fn publish_edit(room: &mut Room, message: &ChatEntry) -> Result<(), RoomError> {
    let event = ChatEvent::new(message, |message| ServerMessage::ChatMessageEdited {
        message,
    })?;
    let event_for = |p: &Participant| {
        let files = can_read_files(
            room.persisted,
            p,
            message.participant_id,
            message.recipient_id,
        );
        (p.sender.clone(), event.for_viewer(files))
    };
    let viewers: Vec<_> = if message.recipient_id.is_some() {
        room.social
            .history
            .iter()
            .find(|entry| entry.message.message_id == message.message_id)
            .map(|entry| {
                room.participants
                    .values()
                    .filter(|p| visible(entry, p))
                    .map(event_for)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        room.participants
            .values()
            .filter(|p| !p.social.ignored.contains(&message.participant_id))
            .map(event_for)
            .collect()
    };
    room.social.edit_message(message);
    for (sender, event) in viewers {
        let _ = try_send_essential(&room.metrics, &sender, event);
    }
    Ok(())
}

fn publish_pins(room: &Room) -> Result<(), RoomError> {
    let mut encoded = HashMap::new();
    for viewer in room.participants.values() {
        let mut mask = 0u8;
        let mut files = 0u8;
        let messages: Vec<_> = room
            .social
            .pins
            .iter()
            .enumerate()
            .filter_map(|(index, message)| {
                if viewer.social.ignored.contains(&message.participant_id) {
                    None
                } else {
                    mask |= 1 << index;
                    let entry = message_for_viewer(message.clone(), room.persisted, viewer);
                    if !entry.attachments.is_empty() {
                        files |= 1 << index;
                    }
                    Some(entry)
                }
            })
            .collect();
        let event = match encoded.entry((mask, files)) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(encode(&ServerMessage::PinnedMessagesChanged { messages })?)
            }
        };
        let _ = try_send_essential(&room.metrics, &viewer.sender, event.clone());
    }
    Ok(())
}

fn can_private_message(sender: &Participant, recipient: &Participant) -> bool {
    sender.id != recipient.id
        && recipient.social.allow_private_messages
        && !recipient.social.ignored.contains(&sender.id)
        && !sender.social.ignored.contains(&recipient.id)
}

/// An HTTP first message may use the same account-to-account authority as an
/// admitted room send. The caller holds that room's control gate through commit.
pub(super) fn can_start_account_conversation(
    room: &Room,
    sender: &ParticipantId,
    recipient: &ParticipantId,
) -> bool {
    let (Some(sender), Some(recipient)) = (
        room.participants.get(sender),
        room.participants.get(recipient),
    ) else {
        return false;
    };
    sender.authenticated
        && recipient.authenticated
        && sender.social.connected
        && recipient.social.connected
        && !sender.sender.is_closed()
        && !recipient.sender.is_closed()
        && !room
            .settings
            .as_ref()
            .is_some_and(|settings| !settings.allow_chat)
        && moderation::can_chat(
            &sender.punitive,
            sender.role,
            room.settings
                .as_ref()
                .is_some_and(|settings| settings.moderated),
        )
        && can_private_message(sender, recipient)
}
impl RoomSocial {
    fn reconcile_reactions(&mut self, message: &ChatEntry) {
        if let Some(index) = self.history.iter().position(|entry| {
            entry.message.message_id == message.message_id && entry.message.removed_at.is_none()
        }) {
            self.history[index]
                .message
                .reactions
                .clone_from(&message.reactions);
            self.recount(index);
        }
    }

    /// Scrub both replay and deduplication receipts before broadcasting removal.
    fn remove_message(
        &mut self,
        message_id: &MessageId,
        removed_at: chrono::DateTime<chrono::Utc>,
    ) {
        self.pins
            .retain(|message| message.message_id != *message_id);
        self.history_bytes = 0;
        for entry in &mut self.history {
            redact_message(&mut entry.message, message_id, removed_at);
            entry.bytes = serde_json::to_vec(&entry.message).map_or(HISTORY_BYTES, |v| v.len());
            self.history_bytes += entry.bytes;
        }
        self.receipt_bytes = 0;
        for entry in &mut self.receipts {
            redact_message(&mut entry.message, message_id, removed_at);
            entry.bytes =
                serde_json::to_vec(&entry.message).map_or(CHAT_RECEIPT_BYTES, |v| v.len());
            self.receipt_bytes += entry.bytes;
        }
        self.trim_history();
        while self.receipt_bytes > CHAT_RECEIPT_BYTES {
            let Some(entry) = self.receipts.pop_front() else {
                break;
            };
            self.receipt_bytes = self.receipt_bytes.saturating_sub(entry.bytes);
        }
    }
    fn edit_message(&mut self, edited: &ChatEntry) {
        let stale = self
            .history
            .iter()
            .map(|entry| &entry.message)
            .chain(self.receipts.iter().map(|entry| &entry.message))
            .chain(self.pins.iter())
            .any(|message| {
                message.message_id == edited.message_id
                    && (message.removed_at.is_some() || message.revision > edited.revision)
            });
        if stale {
            return;
        }
        let excerpt = history::quote_excerpt(&edited.content);
        let update = |message: &mut ChatEntry| {
            if message.removed_at.is_some() {
                return;
            }
            if message.message_id == edited.message_id && message.revision <= edited.revision {
                // Reactions have their own ordered event; an older edited body must not undo them.
                message.content.clone_from(&edited.content);
                message.revision = edited.revision;
                message.edited_at.clone_from(&edited.edited_at);
            }
            if let Some(reply) = &mut message.reply_to
                && reply.message_id == edited.message_id
            {
                reply.excerpt.clone_from(&excerpt);
            }
        };
        self.history_bytes = 0;
        for entry in &mut self.history {
            update(&mut entry.message);
            entry.bytes = serde_json::to_vec(&entry.message).map_or(HISTORY_BYTES, |v| v.len());
            self.history_bytes += entry.bytes;
        }
        self.receipt_bytes = 0;
        for entry in &mut self.receipts {
            update(&mut entry.message);
            entry.bytes =
                serde_json::to_vec(&entry.message).map_or(CHAT_RECEIPT_BYTES, |v| v.len());
            self.receipt_bytes += entry.bytes;
        }
        for message in &mut self.pins {
            update(message);
        }
        self.trim_history();
        while self.receipt_bytes > CHAT_RECEIPT_BYTES {
            let Some(entry) = self.receipts.pop_front() else {
                break;
            };
            self.receipt_bytes = self.receipt_bytes.saturating_sub(entry.bytes);
        }
    }
    fn prune_receipts(&mut self, now: std::time::Instant) {
        while self
            .receipts
            .front()
            .is_some_and(|entry| now.duration_since(entry.accepted_at) >= CHAT_RECEIPT_TTL)
        {
            if let Some(entry) = self.receipts.pop_front() {
                self.receipt_bytes = self.receipt_bytes.saturating_sub(entry.bytes);
            }
        }
    }

    fn make_receipt_room(&mut self, sender_session: Uuid, bytes: usize) {
        // Accepted newer messages must not stall on a confirmation cache. The
        // membership watermark still prevents evicted sequenced attempts from
        // being delivered twice; their status simply becomes unconfirmed.
        while self
            .receipts
            .iter()
            .filter(|entry| entry.sender_session == sender_session)
            .count()
            >= CHAT_RECEIPTS_PER_MEMBER
        {
            let oldest = self
                .receipts
                .iter()
                .position(|entry| entry.sender_session == sender_session);
            let Some(entry) = oldest.and_then(|index| self.receipts.remove(index)) else {
                break;
            };
            self.receipt_bytes -= entry.bytes;
        }
        while self.receipts.len() >= CHAT_RECEIPTS
            || bytes > CHAT_RECEIPT_BYTES.saturating_sub(self.receipt_bytes)
        {
            let Some(entry) = self.receipts.pop_front() else {
                break;
            };
            self.receipt_bytes -= entry.bytes;
        }
    }

    /// Whether this identity reported within the cooldown. Expired entries
    /// are dropped here, so the map never outgrows one cooldown of reporters.
    pub(crate) fn report_cooldown_active(&mut self, key: &str, now: std::time::Instant) -> bool {
        self.report_cooldowns
            .retain(|_, at| now.duration_since(*at) < REPORT_COOLDOWN);
        self.report_cooldowns
            .get(key)
            .is_some_and(|at| now.duration_since(*at) < REPORT_COOLDOWN)
    }

    pub(crate) fn note_report(&mut self, key: String, now: std::time::Instant) {
        self.report_cooldowns.insert(key, now);
    }

    /// Drop an account's runtime ban and say what name it was recorded under.
    pub(crate) fn forget_user_ban(&mut self, participant_id: &ParticipantId) -> Option<String> {
        let mut name = None;
        self.bans.retain(|_, ban| {
            let matches = ban.entry.authenticated
                && ban.participant_ids.iter().any(|id| id == participant_id);
            if matches {
                name = Some(ban.entry.display_name.clone());
            }
            !matches
        });
        name
    }

    /// Retire every cached sanction for the selected account or canonical guest
    /// address. The caller removes the returned identities from room gate caches.
    pub(super) fn forget_ban(
        &mut self,
        user: Option<&ParticipantId>,
        guest_ip: Option<IpAddr>,
    ) -> Vec<ParticipantId> {
        let mut affected = Vec::new();
        self.bans.retain(|_, ban| {
            let matches = user.is_some_and(|user| ban.participant_ids.iter().any(|id| id == user))
                || guest_ip.is_some_and(|ip| ban.guest_ip == Some(ip));
            if matches {
                affected.extend(ban.participant_ids.iter().cloned());
            }
            !matches
        });
        affected
    }

    pub(crate) fn record_moderation_event(&mut self, event: ModerationEvent) {
        if self.moderation_events.len() >= MAX_RUNTIME_MODERATION_EVENTS {
            self.moderation_events.pop_front();
        }
        self.moderation_events.push_back(event);
    }

    /// Resolve the open runtime report a sanction answers; a report this room
    /// never received is refused.
    pub(crate) fn link_report(&mut self, report_id: &str) -> Result<(), RoomError> {
        let report = self
            .reports
            .iter_mut()
            .find(|report| report.report_id == report_id)
            .ok_or_else(|| Refusal::NotFound("Report not found".into()))?;
        if report.status == ReportStatus::Open {
            report.status = ReportStatus::Resolved;
            report.resolved_at = Some(chrono::Utc::now().to_rfc3339());
        }
        Ok(())
    }

    fn report_outcome(&self, report_id: &str) -> Option<ReportOutcome> {
        self.moderation_events
            .iter()
            .rev()
            .find(|event| event.report_id.as_deref() == Some(report_id))
            .map(|event| ReportOutcome {
                action: event.action.as_str().to_string(),
                created_at: event.created_at.to_rfc3339(),
            })
    }
    fn remember(
        &mut self,
        sender_session: Uuid,
        recipient_session: Option<Uuid>,
        sender_authenticated: bool,
        message: ChatEntry,
    ) {
        // Names and identifiers also count, keeping retention bounded even with short text.
        let bytes = serde_json::to_vec(&message).map_or(HISTORY_BYTES, |v| v.len());
        self.history_bytes += bytes;
        self.history.push_back(HistoryEntry {
            sequence: self.next_sequence,
            sender_session,
            recipient_session,
            sender_authenticated,
            message,
            bytes,
        });
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.trim_history();
    }
    /// Re-counts an entry whose reactions changed, then trims to the budget.
    fn recount(&mut self, index: usize) {
        if let Some(entry) = self.history.get_mut(index) {
            let bytes = serde_json::to_vec(&entry.message).map_or(HISTORY_BYTES, |v| v.len());
            self.history_bytes = self.history_bytes.saturating_sub(entry.bytes) + bytes;
            entry.bytes = bytes;
        }
        self.trim_history();
    }
    fn trim_history(&mut self) {
        while self.history.len() > HISTORY_MESSAGES || self.history_bytes > HISTORY_BYTES {
            match self.history.pop_front() {
                Some(old) => self.history_bytes = self.history_bytes.saturating_sub(old.bytes),
                None => break,
            }
        }
    }
    pub(crate) fn reserve_ban(&mut self) -> Result<(), RoomError> {
        let now = std::time::Instant::now();
        self.bans
            .retain(|_, ban| ban.expiry.is_none_or(|expiry| expiry > now));
        if self.bans.len() >= MAX_RUNTIME_BANS {
            return Err(Refusal::Forbidden("Room ban capacity reached".into()).into());
        }
        Ok(())
    }
    pub(crate) fn record_ban(
        &mut self,
        name: String,
        authenticated: bool,
        participant_ids: Vec<ParticipantId>,
        ip: Option<IpAddr>,
        reason: Option<&str>,
        duration: Option<u64>,
    ) {
        let id = Uuid::new_v4().to_string();
        self.bans.insert(
            id.clone(),
            RuntimeBan {
                entry: BanEntry {
                    ban_id: id,
                    display_name: name,
                    authenticated,
                    reason: reason.map(String::from),
                    expires_at: duration.map(|s| {
                        (chrono::Utc::now() + chrono::Duration::seconds(s as i64)).to_rfc3339()
                    }),
                },
                participant_ids,
                guest_ip: (!authenticated)
                    .then_some(ip)
                    .flatten()
                    .map(crate::net::cohort),
                expiry: duration.and_then(|s| {
                    std::time::Instant::now().checked_add(std::time::Duration::from_secs(s))
                }),
            },
        );
    }
}

impl Room {
    /// Tell a conversation's recipients that `sender_id` is composing: everyone
    /// who would receive the message and does not ignore the sender, at most
    /// once per `TYPING_INTERVAL`. A sender who cannot chat is silently dropped.
    pub(crate) fn relay_typing(
        &mut self,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target: Option<&ParticipantId>,
    ) -> Result<(), RoomError> {
        let now = std::time::Instant::now();
        let moderated = self.settings.as_ref().is_some_and(|s| s.moderated);
        let chat_allowed = !self.settings.as_ref().is_some_and(|s| !s.allow_chat);
        let (relay, target_accepts) = {
            let sender = RoomManager::participant_for_sender(self, sender_id, expected_sender)?;
            let allowed = chat_allowed
                && moderation::can_chat(&sender.punitive, sender.role, moderated)
                && !sender
                    .social
                    .last_typing
                    .is_some_and(|last| now.duration_since(last) < TYPING_INTERVAL);
            let target_accepts = target.is_some_and(|target| {
                target != sender_id
                    && !sender.social.ignored.contains(target)
                    && self.participants.get(target).is_some_and(|recipient| {
                        recipient.social.allow_private_messages
                            && !recipient.social.ignored.contains(sender_id)
                    })
            });
            (allowed, target_accepts)
        };
        if !relay {
            return Ok(());
        }
        if let Some(sender) = self.participants.get_mut(sender_id) {
            sender.social.last_typing = Some(now);
        }
        let event = ServerMessage::ParticipantTyping {
            participant_id: *sender_id,
            target_participant_id: target.copied(),
        };
        let json = encode(&event)?;
        match target {
            Some(target) => {
                if target_accepts && let Some(recipient) = self.participants.get(target) {
                    self.try_send_broadcast(&recipient.sender, json, &event);
                }
            }
            None => {
                for participant in self.participants.values() {
                    if participant.id != *sender_id
                        && !participant.social.ignored.contains(sender_id)
                    {
                        self.try_send_broadcast(&participant.sender, json.clone(), &event);
                    }
                }
            }
        }
        Ok(())
    }
}

/// A social request's context: its room, the acting participant on this
/// connection and the standing admitted before the handler ran. The handler
/// owns the room's write guard, a [`HeldRoom`], as a separate value: it gives
/// the guard up around every await through [`release`], whose [`Released`]
/// token [`SocialRequest::persist`] borrows and [`SocialRequest::reacquire`]
/// takes back after checking that the room is still live and the actor still
/// bound to this connection. The handlers reach the room's lock only through
/// those two, which both need the token, so for the guard the dispatcher hands
/// over and `reacquire` returns, using the room while it is not held, or
/// reacquiring it while it is, does not compile. A guard taken from the
/// manager's own room table is outside this scheme.
struct SocialRequest<'a> {
    room_id: &'a RoomId,
    participant_id: &'a ParticipantId,
    expected_sender: &'a mpsc::Sender<crate::OutboundJson>,
    room_lock: &'a std::sync::Arc<tokio::sync::RwLock<Room>>,
    actor_role: roles::Role,
    actor_name: String,
    actor_authenticated: bool,
}

/// The room a social handler works under between its awaits.
type HeldRoom<'a> = tokio::sync::RwLockWriteGuard<'a, Room>;

/// The release token in a module of its own: its field is private to this
/// module, so no handler module can mint one except through [`release`].
mod hand_off {
    use super::HeldRoom;

    /// Proof that the handler gave the room up for an await.
    pub(super) struct Released(());

    /// Gives the room up for an await. Only this mints the token that
    /// [`SocialRequest::reacquire`](super::SocialRequest::reacquire) consumes
    /// and [`SocialRequest::persist`](super::SocialRequest::persist) borrows,
    /// so for the guard the dispatcher hands over and `reacquire` returns, a
    /// handler holds either the room or the token, never both. A guard taken
    /// from the manager's own room table is outside this scheme.
    pub(super) fn release(room: HeldRoom<'_>) -> Released {
        drop(room);
        Released(())
    }
}

impl<'a> SocialRequest<'a> {
    /// Takes the room back after an await: it must still be live and the actor
    /// still bound to this connection. A handler that needs only that check
    /// drops the returned guard at once.
    async fn reacquire(&self, _released: Released) -> Result<HeldRoom<'a>, RoomError> {
        let lock = self.room_lock;
        let room = lock.write().await;
        room.ensure_live()?;
        RoomManager::participant_for_sender(&room, self.participant_id, self.expected_sender)?;
        Ok(room)
    }

    /// Persists while the room is released: quarantining a commit in doubt takes its write lock.
    async fn persist<T>(
        &self,
        manager: &RoomManager,
        released: &Released,
        persistence: impl Future<Output = Result<T, RoomError>>,
    ) -> Result<T, RoomError> {
        self.persist_until(
            manager,
            released,
            tokio::time::Instant::now() + control::PERSISTENCE_TIMEOUT,
            persistence,
        )
        .await
    }

    /// [`Self::persist`] against an absolute deadline, kept separate for
    /// deterministic timer tests. A commit left in doubt may have applied, and
    /// a retry could apply a toggle such as a reaction twice, so it answers
    /// `timed_out`; every other failure passes through as it is.
    async fn persist_until<T>(
        &self,
        manager: &RoomManager,
        _released: &Released,
        deadline: tokio::time::Instant,
        persistence: impl Future<Output = Result<T, RoomError>>,
    ) -> Result<T, RoomError> {
        let room_id = self.room_id;
        manager
            .persist_room_until(room_id, self.room_lock, deadline, persistence)
            .await
            .map_err(|error| {
                if !control::persistence_is_indeterminate(&error) {
                    return error;
                }
                warn!(room = %room_id.log_handle(), %error, "Social change left in doubt");
                Refusal::TimedOut("This change may not have been saved".into()).into()
            })
    }

    /// The acting participant in the room this request holds. Admission and
    /// [`Self::reacquire`] bind the actor under that same write lock, so the
    /// refusal stands only for a request whose actor is gone.
    fn actor<'r>(&self, room: &'r Room) -> Result<&'r Participant, RoomError> {
        room.participants
            .get(self.participant_id)
            .ok_or_else(|| Refusal::NotFound("Participant not found".into()).into())
    }

    /// [`Self::actor`], for a change to the acting participant.
    fn actor_mut<'r>(&self, room: &'r mut Room) -> Result<&'r mut Participant, RoomError> {
        room.participants
            .get_mut(self.participant_id)
            .ok_or_else(|| Refusal::NotFound("Participant not found".into()).into())
    }
}

impl RoomManager {
    /// Live membership and original-message visibility are checked for every
    /// grant and every byte fetch, including reconnect/rejoin and removal.
    pub(crate) async fn attachment_grant_context(
        &self,
        room_id: &RoomId,
        participant_id: &ParticipantId,
        expected_sender: Option<&mpsc::Sender<crate::OutboundJson>>,
        media_session: Option<Uuid>,
        attachment_id: Uuid,
        location: &crate::attachments::AttachmentLocation,
    ) -> Option<Uuid> {
        let room_lock = self.get_room(room_id).ok()?;
        let room = room_lock.read().await;
        if room.deleting {
            return None;
        }
        let viewer = room.participants.get(participant_id)?;
        if !viewer.authenticated
            || !viewer.social.connected
            || viewer.sender.is_closed()
            || expected_sender.is_some_and(|sender| !viewer.sender.same_channel(sender))
            || media_session.is_some_and(|session| viewer.media_session_id != session)
        {
            return None;
        }
        let live = room.social.history.iter().any(|entry| {
            visible(entry, viewer)
                && can_read_files(
                    room.persisted,
                    viewer,
                    entry.message.participant_id,
                    entry.message.recipient_id,
                )
                && entry.message.removed_at.is_none()
                && entry
                    .message
                    .attachments
                    .iter()
                    .any(|file| file.id == attachment_id)
                && Some(entry.message.message_id.as_uuid())
                    == location.message_id.or(location.ephemeral_message_id)
        });
        let retained_public = location.message_id.is_some()
            && can_read_files(
                room.persisted,
                viewer,
                ParticipantId::from(location.owner_id),
                None,
            )
            && !viewer
                .social
                .ignored
                .contains(&ParticipantId::from(location.owner_id))
            && location.room_id.as_deref() == Some(room_id.as_str())
            && room.persisted
            && room
                .settings
                .as_ref()
                .is_some_and(|settings| settings.history_retention_days > 0);
        (live || retained_public).then_some(viewer.media_session_id)
    }

    pub(crate) async fn relay_typing(
        &self,
        room_id: &RoomId,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        target: Option<&ParticipantId>,
    ) -> Result<(), RoomError> {
        let room_lock = self.get_room(room_id)?;
        let mut room = room_lock.write().await;
        room.relay_typing(sender_id, expected_sender, target)
    }

    /// Test convenience: a public or private chat command exactly as a socket
    /// would deliver it, dispatched through [`Self::handle_chat_command`].
    #[cfg(test)]
    pub(crate) async fn send_social_chat(
        &self,
        room_id: &RoomId,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        content: String,
        (client_message_id, sequence): (String, u64),
        recipient_id: Option<&ParticipantId>,
    ) -> Result<(), RoomError> {
        let command = match recipient_id {
            Some(target) => ClientMessage::PrivateMessage {
                target_participant_id: target.to_owned(),
                content,
                attachment_ids: Vec::new(),
                client_message_id,
                sequence,
                reply_to: None,
            },
            None => ClientMessage::ChatMessage {
                content,
                attachment_ids: Vec::new(),
                client_message_id,
                sequence,
                reply_to: None,
            },
        };
        self.handle_chat_command(room_id, sender_id, expected_sender, &command)
            .await
    }

    pub(crate) async fn handle_chat_command(
        &self,
        room_id: &RoomId,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        command: &ClientMessage,
    ) -> Result<(), RoomError> {
        let attempt = match command {
            ClientMessage::ChatMessage {
                content,
                attachment_ids,
                client_message_id,
                sequence,
                reply_to,
            } => ChatAttempt {
                content: content.clone(),
                attachment_ids: attachment_ids.clone(),
                client_message_id: client_message_id.clone(),
                recipient_id: None,
                sequence: *sequence,
                retry_session: None,
                reply_to: *reply_to,
            },
            ClientMessage::PrivateMessage {
                content,
                attachment_ids,
                client_message_id,
                target_participant_id,
                sequence,
                reply_to,
            } => ChatAttempt {
                content: content.clone(),
                attachment_ids: attachment_ids.clone(),
                client_message_id: client_message_id.clone(),
                recipient_id: Some(*target_participant_id),
                sequence: *sequence,
                retry_session: None,
                reply_to: *reply_to,
            },
            ClientMessage::RetryChatMessage(message) => ChatAttempt {
                content: message.content.clone(),
                attachment_ids: message.attachment_ids.clone(),
                client_message_id: message.client_message_id.clone(),
                recipient_id: message.target_participant_id,
                sequence: message.sequence,
                retry_session: Some(message.chat_session_id.clone()),
                reply_to: message.reply_to,
            },
            _ => return Err(Refusal::Invalid("Invalid chat command".into()).into()),
        };
        self.submit_chat_attempt(room_id, sender_id, expected_sender, attempt)
            .await
    }

    async fn submit_chat_attempt(
        &self,
        room_id: &RoomId,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        attempt: ChatAttempt,
    ) -> Result<(), RoomError> {
        let room_lock = self.get_room(room_id)?;
        let mut room = room_lock.write().await;
        let durable = self.db_pool.is_some()
            && if let Some(recipient) = attempt.recipient_id.as_ref() {
                room.participants
                    .get(sender_id)
                    .is_some_and(|sender| sender.authenticated)
                    && room
                        .participants
                        .get(recipient)
                        .is_some_and(|recipient| recipient.authenticated)
            } else {
                room.persisted
                    && room
                        .settings
                        .as_ref()
                        .is_some_and(|settings| settings.history_retention_days > 0)
            };
        if !durable && attempt.attachment_ids.is_empty() {
            // Validate and publish ephemeral chat in this same state-lock turn.
            // It has no persistence phase that could race a consent change.
            return Self::process_chat_attempt(&mut room, sender_id, expected_sender, attempt);
        }
        drop(room);
        let sender_id = sender_id.to_owned();
        let expected_sender = expected_sender.clone();
        self.run_room_control(room_id, move |manager, room_id, _control| async move {
            let room_lock = manager.get_room(&room_id)?;
            let mut room = room_lock.write().await;
            let saved_reply = if attempt.recipient_id.is_none()
                && room.persisted
                && room
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.history_retention_days > 0)
                && let Some(id) = attempt.reply_to.as_ref()
            {
                let actor = Self::participant_for_sender(&room, &sender_id, &expected_sender)?;
                if quote_reply(&room.social.history, actor, None, id).is_err() {
                    let pool = manager
                        .db_pool
                        .as_ref()
                        .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
                    drop(room);
                    let saved = tokio::time::timeout(
                        control::PERSISTENCE_TIMEOUT,
                        history::lookup_public(pool, room_id.as_str(), id),
                    )
                    .await
                    .map_err(|_| Refusal::TimedOut("Chat history timed out".into()))??;
                    room = room_lock.write().await;
                    room.ensure_live()?;
                    Self::participant_for_sender(&room, &sender_id, &expected_sender)?;
                    saved.map(|(message, _authenticated)| message)
                } else {
                    None
                }
            } else {
                None
            };
            let Some(mut prepared) = Self::prepare_chat_attempt_with_saved_reply(
                &mut room,
                &sender_id,
                &expected_sender,
                attempt,
                saved_reply.as_ref(),
            )?
            else {
                return Ok(());
            };
            let retention_days = if prepared.message.recipient_id.is_some() {
                history::PM_RETENTION_DAYS
            } else {
                room.settings
                    .as_ref()
                    .map_or(0, |s| s.history_retention_days)
            };
            if prepared.persist {
                let pool = manager
                    .db_pool
                    .as_ref()
                    .ok_or_else(|| Refusal::Unavailable("History unavailable".into()))?;
                drop(room);
                let public_room = prepared
                    .message
                    .recipient_id
                    .is_none()
                    .then_some(room_id.as_str());
                let persisted = manager
                    .persist_room(
                        &room_id,
                        &room_lock,
                        history::persist_message(
                            pool,
                            public_room,
                            prepared.sender_session,
                            prepared.sender_authenticated,
                            retention_days,
                            &prepared.message,
                            &prepared.attachment_ids,
                        ),
                    )
                    .await;
                prepared.message = match persisted {
                    Ok(saved) => {
                        // A live saved receipt can re-establish delivery in this
                        // room after its in-memory receipt was evicted.
                        manager.account_updates().private_message(&saved.message);
                        saved.message
                    }
                    Err(error) => {
                        return chat_persistence_failure(
                            &manager.metrics,
                            &expected_sender,
                            &room_id,
                            &prepared.message.client_message_id,
                            error,
                        );
                    }
                };
                prepared.receipt_bytes = receipt_size(&prepared.message)?;
                prepared.durable = true;
                room = room_lock.write().await;
                room.ensure_live()?;
                Self::participant_for_sender(&room, &sender_id, &expected_sender)?;
            } else if !prepared.attachment_ids.is_empty() {
                let pool = manager
                    .db_pool
                    .as_ref()
                    .ok_or_else(|| Refusal::Unavailable("Attachments unavailable".into()))?;
                drop(room);
                let attached = manager
                    .persist_room(
                        &room_id,
                        &room_lock,
                        crate::attachments::bind_ephemeral(
                            pool,
                            sender_id.as_uuid(),
                            &prepared.attachment_ids,
                            prepared.message.message_id.as_uuid(),
                            room_id.as_str(),
                        ),
                    )
                    .await;
                prepared.message.attachments = match attached {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        return chat_persistence_failure(
                            &manager.metrics,
                            &expected_sender,
                            &room_id,
                            &prepared.message.client_message_id,
                            error,
                        );
                    }
                };
                prepared.receipt_bytes = receipt_size(&prepared.message)?;
                room = room_lock.write().await;
                room.ensure_live()?;
                Self::participant_for_sender(&room, &sender_id, &expected_sender)?;
            }
            Self::finish_chat_attempt(&mut room, &sender_id, &expected_sender, prepared)
        })
        .await
    }

    /// Own committed completion before another await can cancel the request.
    /// Scheduling never acquires another room's gate while the origin holds one.
    fn schedule_inbox_edit(&self, message: &ChatEntry) -> Option<tokio::task::JoinHandle<()>> {
        self.schedule_inbox_update(message, false)
    }

    fn schedule_inbox_update(
        &self,
        message: &ChatEntry,
        reactions: bool,
    ) -> Option<tokio::task::JoinHandle<()>> {
        use futures_util::StreamExt as _;
        use tracing::Instrument as _;
        let recipient = message.recipient_id?;
        let encoded = serde_json::to_string(&ServerMessage::ChatMessageEdited {
            message: message.clone(),
        })
        .ok()?;
        let event = crate::OutboundJson::from(encoded);
        let rooms: Vec<_> = self
            .rooms
            .read()
            .iter()
            .map(|(id, lock)| (id.clone(), lock.clone()))
            .collect();
        let manager = self.clone();
        let message = message.clone();
        Some(tokio::spawn(
            async move {
                let completion =
                    futures_util::stream::iter(rooms).for_each_concurrent(4, |(id, lock)| {
                        let manager = &manager;
                        let message = &message;
                        let event = &event;
                        let recipient = &recipient;
                        async move {
                            {
                                let room = lock.read().await;
                                if room.deleting
                                    || (!room.participants.contains_key(&message.participant_id)
                                        && !room.participants.contains_key(recipient))
                                {
                                    return;
                                }
                            }
                            // This edit already committed. The admission deadline for
                            // a new write must not discard its runtime completion.
                            let _control = control::lock_room(&lock).await;
                            // HTTP reaction transactions can commit while another
                            // room's gate is busy. Re-read under that gate so a
                            // delayed completion never publishes an older list.
                            let latest;
                            let message = if reactions {
                                let Some(pool) = manager.db_pool.as_ref() else {
                                    return;
                                };
                                let (own, peer, id) = (
                                    message.participant_id.as_uuid(),
                                    recipient.as_uuid(),
                                    message.message_id.as_uuid(),
                                );
                                let Ok(Ok(Some(saved))) = tokio::time::timeout(
                                    control::PERSISTENCE_TIMEOUT,
                                    history::private_message(pool, own, peer, id),
                                )
                                .await
                                else {
                                    return;
                                };
                                latest = saved;
                                &latest
                            } else {
                                message
                            };
                            let reaction_event;
                            let event = if reactions {
                                let Ok(encoded) =
                                    serde_json::to_string(&ServerMessage::MessageReactions {
                                        message_id: message.message_id,
                                        reactions: message.reactions.clone(),
                                    })
                                else {
                                    return;
                                };
                                reaction_event = crate::OutboundJson::from(encoded);
                                &reaction_event
                            } else {
                                event
                            };
                            let mut room = lock.write().await;
                            let Ok(_admission) = manager.drain.admit() else {
                                return;
                            };
                            let current_rooms = manager.rooms.read();
                            if room.deleting
                                || !current_rooms
                                    .get(&id)
                                    .is_some_and(|current| Arc::ptr_eq(current, &lock))
                                || (!room.participants.contains_key(&message.participant_id)
                                    && !room.participants.contains_key(recipient))
                            {
                                return;
                            }
                            if reactions {
                                room.social.reconcile_reactions(message);
                            } else {
                                room.social.edit_message(message);
                            }
                            for person in room.participants.values().filter(|p| {
                                p.authenticated
                                    && (p.id == message.participant_id || p.id == *recipient)
                            }) {
                                let peer = if person.id == *recipient {
                                    message.participant_id
                                } else {
                                    *recipient
                                };
                                if person.social.accepts_inbox_from(&peer) {
                                    let _ = try_send_essential(
                                        &manager.metrics,
                                        &person.sender,
                                        event.clone(),
                                    );
                                }
                            }
                        }
                    });
                tokio::select! {
                    biased;
                    _ = manager.drain.wait() => {},
                    () = completion => {},
                }
            }
            .in_current_span(),
        ))
    }

    /// Observe completion when the HTTP caller stays connected. Dropping this
    /// observer detaches the owned task, preserving a committed edit's fan-out.
    pub(crate) async fn deliver_inbox_edit(&self, message: &ChatEntry) {
        self.account_updates().private_message(message);
        if let Some(completion) = self.schedule_inbox_edit(message)
            && let Err(error) = completion.await
        {
            warn!(%error, "Committed private edit reconciliation failed");
        }
    }

    /// The mutation is already committed; the owned completion survives its
    /// caller disappearing and reconciles each room from current durable state.
    pub(crate) async fn deliver_inbox_reactions(&self, message: &ChatEntry) {
        self.account_updates().private_message(message);
        if let Some(completion) = self.schedule_inbox_update(message, true)
            && let Err(error) = completion.await
        {
            warn!(%error, "Committed private reaction reconciliation failed");
        }
    }

    #[cfg(test)]
    fn test_send_sequence(room: &Room, sender_id: &ParticipantId, client_message_id: &str) -> u64 {
        let Some(sender) = room.participants.get(sender_id) else {
            return 1;
        };
        room.social
            .receipts
            .iter()
            .find(|receipt| {
                receipt.sender_session == sender.media_session_id
                    && receipt.message.client_message_id == client_message_id
            })
            .map_or(sender.social.chat_high_water + 1, |receipt| {
                receipt.sequence
            })
    }

    #[cfg(test)]
    fn process_social_chat(
        room: &mut Room,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        content: String,
        client_message_id: String,
        recipient_id: Option<&ParticipantId>,
    ) -> Result<(), RoomError> {
        let sequence = Self::test_send_sequence(room, sender_id, &client_message_id);
        Self::process_chat_attempt(
            room,
            sender_id,
            expected_sender,
            ChatAttempt {
                content,
                attachment_ids: Vec::new(),
                client_message_id,
                recipient_id: recipient_id.copied(),
                sequence,
                retry_session: None,
                reply_to: None,
            },
        )
    }

    fn prepare_chat_attempt(
        room: &mut Room,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        attempt: ChatAttempt,
    ) -> Result<Option<PreparedChat>, RoomError> {
        Self::prepare_chat_attempt_with_saved_reply(room, sender_id, expected_sender, attempt, None)
    }

    fn prepare_chat_attempt_with_saved_reply(
        room: &mut Room,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        attempt: ChatAttempt,
        saved_reply: Option<&ChatEntry>,
    ) -> Result<Option<PreparedChat>, RoomError> {
        let ChatAttempt {
            content,
            attachment_ids,
            client_message_id,
            recipient_id,
            sequence,
            retry_session,
            reply_to,
        } = attempt;
        let recipient_id = recipient_id.as_ref();
        if (content.trim().is_empty() && attachment_ids.is_empty()) || content.len() > 4096 {
            return Err(
                Refusal::Invalid("Message must contain 1–4096 bytes of text".into()).into(),
            );
        }
        if !crate::labels::is_plain_text(&content) {
            return Err(
                Refusal::Invalid("Message contains hidden formatting characters".into()).into(),
            );
        }
        if !crate::attachments::valid_ids(&attachment_ids) {
            return Err(Refusal::Invalid("Attach at most four different files".into()).into());
        }
        if !valid_correlation_id(&client_message_id) {
            return Err(Refusal::Invalid("Invalid message ID".into()).into());
        }
        if !(1..=MAX_CHAT_SEQUENCE).contains(&sequence) {
            return Err(Refusal::Invalid("Invalid chat attempt".into()).into());
        }
        room.ensure_live()?;
        let now = std::time::Instant::now();
        room.social.prune_receipts(now);
        let sender = Self::participant_for_sender(room, sender_id, expected_sender)?;
        if !attachment_ids.is_empty() && !sender.authenticated {
            return Err(Refusal::Forbidden("Sign in to attach files".into()).into());
        }
        let metrics = room.metrics.clone();
        let unknown = |reason| {
            send(
                &metrics,
                expected_sender,
                &ServerMessage::MessageRetryResult {
                    client_message_id: client_message_id.clone(),
                    outcome: ChatRetryOutcome::Unknown,
                    reason,
                },
            )
        };
        if retry_session.as_ref().is_some_and(|session| {
            session.parse::<Uuid>().ok() != Some(sender.social.chat_session_id)
        }) {
            return unknown(ChatRetryReason::SessionChanged).map(|()| None);
        }
        let sender_session = sender.media_session_id;
        if let Some(existing) = room.social.receipts.iter().find(|entry| {
            entry.sender_session == sender_session
                && entry.message.client_message_id == client_message_id
        }) {
            if (existing.message.removed_at.is_none()
                && existing.message.edited_at.is_none()
                && (existing.message.content != content
                    || replied_to(&existing.message) != reply_to))
                || (existing.message.removed_at.is_none()
                    && existing
                        .message
                        .attachments
                        .iter()
                        .map(|file| file.id)
                        .collect::<Vec<_>>()
                        != attachment_ids)
                || existing.message.recipient_id.as_ref() != recipient_id
                || existing.sequence != sequence
            {
                if retry_session.is_none() {
                    return Err(Refusal::Invalid("Message ID was already used".into()).into());
                }
                return unknown(ChatRetryReason::Conflict).map(|()| None);
            }
            return acknowledge_chat(&room.metrics, expected_sender, existing.message.clone())
                .map(|()| None);
        }
        // This watermark survives receipt expiry and history eviction for the
        // exact membership. Missing older attempts must never be broadcast again.
        if sequence <= sender.social.chat_high_water {
            return unknown(if sequence == sender.social.chat_high_water {
                ChatRetryReason::ReceiptExpired
            } else {
                ChatRetryReason::SequenceSuperseded
            })
            .map(|()| None);
        }
        // Without a receipt the original recipient's membership is unknown.
        // Never deliver retained private text into a replacement membership.
        if retry_session.is_some() && recipient_id.is_some() {
            return unknown(ChatRetryReason::RecipientUnconfirmed).map(|()| None);
        }
        let moderated = room.settings.as_ref().is_some_and(|s| s.moderated);
        if room.settings.as_ref().is_some_and(|s| !s.allow_chat)
            || !moderation::can_chat(&sender.punitive, sender.role, moderated)
        {
            return Err(Refusal::Forbidden("You are not allowed to chat".into()).into());
        }
        let sender_authenticated = sender.authenticated;
        let sender_name = sender.name.clone();
        let sender_style = sender.chat_style.clone();
        if let Some(existing) = room.social.history.iter().find(|entry| {
            entry.sender_session == sender_session
                && entry.message.client_message_id == client_message_id
        }) {
            if (existing.message.removed_at.is_none()
                && existing.message.edited_at.is_none()
                && (existing.message.content != content
                    || replied_to(&existing.message) != reply_to))
                || (existing.message.removed_at.is_none()
                    && existing
                        .message
                        .attachments
                        .iter()
                        .map(|file| file.id)
                        .collect::<Vec<_>>()
                        != attachment_ids)
                || existing.message.recipient_id.as_ref() != recipient_id
            {
                return Err(Refusal::Invalid("Message ID was already used".into()).into());
            }
            return acknowledge_chat(&room.metrics, expected_sender, existing.message.clone())
                .map(|()| None);
        }
        let recipient = if let Some(id) = recipient_id {
            let recipient = room
                .participants
                .get(id)
                .ok_or_else(|| Refusal::Unavailable("Private message unavailable".into()))?;
            if !can_private_message(sender, recipient) {
                return Err(Refusal::Unavailable("Private message unavailable".into()).into());
            }
            if !attachment_ids.is_empty() && !recipient.authenticated {
                return Err(Refusal::Forbidden(
                    "The recipient must sign in to receive attachments".into(),
                )
                .into());
            }
            Some((
                recipient.name.clone(),
                recipient.media_session_id,
                recipient.sender.clone(),
            ))
        } else {
            None
        };
        let reply_to = match reply_to {
            Some(id) => Some(
                quote_reply(&room.social.history, sender, recipient_id, &id).or_else(|error| {
                    if recipient_id.is_none()
                        && let Some(original) =
                            saved_reply.filter(|message| message.message_id == id)
                    {
                        return saved_public_reply(original, sender);
                    }
                    Err(error)
                })?,
            ),
            None => None,
        };
        let message = ChatEntry {
            message_id: MessageId::random(),
            client_message_id: client_message_id.clone(),
            participant_id: *sender_id,
            participant_name: sender_name,
            recipient_id: recipient_id.copied(),
            account_conversation: None,
            recipient_name: recipient.as_ref().map(|p| p.0.clone()),
            content,
            attachments: Vec::new(),
            sent_at: chrono::Utc::now(),
            chat_style: sender_style,
            reply_to,
            removed_at: None,
            revision: 0,
            edited_at: None,
            reactions: Vec::new(),
        };
        let receipt_bytes = receipt_size(&message)?;
        if receipt_bytes > CHAT_RECEIPT_BYTES {
            if retry_session.is_some() {
                return unknown(ChatRetryReason::Capacity).map(|()| None);
            }
            return Err(Refusal::Invalid("Chat confirmation exceeds its size limit".into()).into());
        }
        // A private message reaches one bounded queue; only public fan-out
        // draws on the room-wide window. Rejecting a send must not evict an
        // accepted message's confirmation receipt.
        if recipient.is_none() && !room.chat_broadcasts.reserve(now) {
            return Err(Refusal::RateLimited("Room chat rate limit exceeded".into()).into());
        }
        let persist = if recipient_id.is_some() {
            sender_authenticated
                && recipient_id
                    .and_then(|id| room.participants.get(id))
                    .is_some_and(|p| p.authenticated)
        } else {
            room.persisted
                && room
                    .settings
                    .as_ref()
                    .is_some_and(|settings| settings.history_retention_days > 0)
        };
        Ok(Some(PreparedChat {
            message,
            attachment_ids,
            sender_session,
            sender_authenticated,
            recipient,
            sequence,
            receipt_bytes,
            now,
            persist,
            durable: false,
        }))
    }

    fn process_chat_attempt(
        room: &mut Room,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        attempt: ChatAttempt,
    ) -> Result<(), RoomError> {
        if let Some(prepared) =
            Self::prepare_chat_attempt(room, sender_id, expected_sender, attempt)?
        {
            Self::finish_chat_attempt(room, sender_id, expected_sender, prepared)?;
        }
        Ok(())
    }

    fn finish_chat_attempt(
        room: &mut Room,
        sender_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        prepared: PreparedChat,
    ) -> Result<(), RoomError> {
        let PreparedChat {
            message,
            sender_session,
            sender_authenticated,
            recipient,
            sequence,
            receipt_bytes,
            now,
            durable,
            ..
        } = prepared;
        if let Some((_, _, recipient_sender)) = &recipient {
            // Only acknowledged when the recipient's live connection accepted delivery.
            let delivered = send(
                &room.metrics,
                recipient_sender,
                &ServerMessage::PrivateMessageReceived {
                    message: message.clone(),
                },
            );
            if !durable {
                delivered?;
            }
        } else {
            let event = ChatEvent::new(&message, |message| ServerMessage::ChatReceived {
                participant_id: message.participant_id,
                participant_name: message.participant_name,
                content: message.content,
                attachments: message.attachments,
                message_id: message.message_id,
                client_message_id: message.client_message_id,
                sent_at: message.sent_at,
                removed_at: message.removed_at,
                revision: message.revision,
                edited_at: message.edited_at,
                chat_style: message.chat_style,
                reply_to: message.reply_to,
            })?;
            for participant in room.participants.values() {
                if participant.id != *sender_id && !participant.social.ignored.contains(sender_id) {
                    let _ = try_send_essential(
                        &room.metrics,
                        &participant.sender,
                        event.for_viewer(can_read_files(
                            room.persisted,
                            participant,
                            *sender_id,
                            None,
                        )),
                    );
                }
            }
        }
        room.social.make_receipt_room(sender_session, receipt_bytes);
        room.social.receipt_bytes += receipt_bytes;
        room.social.receipts.push_back(ChatReceipt {
            sender_session,
            sequence,
            accepted_at: now,
            bytes: receipt_bytes,
            message: message.clone(),
        });
        // The caller bound the sender under this lock; were it gone, it would
        // have no watermark to advance, and the message is already delivered,
        // so there is nothing to refuse.
        if let Some(sender) = room.participants.get_mut(sender_id) {
            sender.social.chat_high_water = sequence;
        }
        room.social.remember(
            sender_session,
            recipient.as_ref().map(|r| r.1),
            sender_authenticated,
            message.clone(),
        );
        acknowledge_chat(&room.metrics, expected_sender, message)
    }

    pub(crate) async fn handle_social_request(
        &self,
        room_id: &RoomId,
        participant_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        command: &ClientMessage,
    ) -> Result<(), RoomError> {
        let (request_id, _) = command
            .social_request()
            .ok_or_else(|| Refusal::NotFound("Unknown request".into()))?;
        if !valid_correlation_id(request_id) {
            return Err(Refusal::Invalid("Invalid request ID".into()).into());
        }
        if let ClientMessage::GetRoomSnapshot { request_id } = command {
            let room_lock = self.get_room(room_id)?;
            let room = room_lock.read().await;
            room.ensure_live()?;
            let actor = Self::participant_for_sender(&room, participant_id, expected_sender)?;
            let snapshot = self.room_snapshot(&room, actor);
            drop(room);
            return send(
                &self.metrics,
                expected_sender,
                &ServerMessage::SocialResponse {
                    request_id: request_id.clone(),
                    response: SocialResponse::GetRoomSnapshot(snapshot),
                },
            );
        }
        // PM consent changes share control with durable sends, so their ACK
        // cannot overtake a send while it waits for its database commit.
        if matches!(command, ClientMessage::ChangeNickname { .. }) {
            // Keep the large shared dispatcher's state off the signaling
            // task's stack on this direct, non-owned call path.
            return Box::pin(self.handle_social_request_inner(
                room_id,
                participant_id,
                expected_sender,
                command,
                None,
            ))
            .await;
        }

        let participant_id = participant_id.to_owned();
        let sender = expected_sender.clone();
        let command = command.clone();
        self.run_room_control(room_id, move |manager, room_id, control| async move {
            manager
                .handle_social_request_inner(
                    &room_id,
                    &participant_id,
                    &sender,
                    &command,
                    Some(control),
                )
                .await
        })
        .await
    }

    fn room_snapshot(&self, room: &Room, actor: &Participant) -> RoomSnapshot {
        RoomSnapshot {
            participants: room
                .participants
                .values()
                .filter(|p| p.id != actor.id)
                .map(ParticipantInfo::from)
                .collect(),
            messages: room
                .social
                .history
                .iter()
                .filter(|entry| visible(entry, actor))
                .map(|entry| message_for_viewer(entry.message.clone(), room.persisted, actor))
                .collect(),
            lobby: if actor.role >= roles::Role::Moderator {
                room.lobby
                    .values()
                    .map(|p| SnapshotLobbyEntry {
                        participant_id: p.participant_id,
                        display_name: p.name.clone(),
                        authenticated: p.authenticated,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            your_role: actor.role,
            can_read_shared_room_attachments: actor
                .role
                .can_read_shared_room_attachments(room.persisted, actor.authenticated),
            chat_session_id: actor.social.chat_session_id,
            room_settings: room.settings.as_ref().map(RoomSettingsView::from),
            nickname: actor.name.clone(),
            allow_private_messages: actor.social.allow_private_messages,
            ignored_participant_ids: actor.social.ignored.iter().cloned().collect(),
            paused_producer_ids: room
                .participants
                .values()
                .flat_map(|p| p.producers.iter())
                .filter(|(_, record)| record.paused)
                .map(|(id, _)| *id)
                .collect(),
            text_muted: actor.punitive.text_muted,
            cam_banned: actor.punitive.cam_banned,
            can_chat: !room.settings.as_ref().is_some_and(|s| !s.allow_chat)
                && moderation::can_chat(
                    &actor.punitive,
                    actor.role,
                    room.settings.as_ref().is_some_and(|s| s.moderated),
                ),
            local_producer_ids: actor.producers.keys().copied().collect(),
            can_broadcast: Self::participant_can_produce(
                room,
                actor,
                MediaKind::Audio,
                "microphone",
            ),
        }
    }

    async fn handle_social_request_inner(
        &self,
        room_id: &RoomId,
        participant_id: &ParticipantId,
        expected_sender: &mpsc::Sender<crate::OutboundJson>,
        command: &ClientMessage,
        control: Option<super::control::RoomControl>,
    ) -> Result<(), RoomError> {
        let (request_id, _) = command
            .social_request()
            .ok_or_else(|| Refusal::NotFound("Unknown request".into()))?;
        if !valid_correlation_id(request_id) {
            return Err(Refusal::Invalid("Invalid request ID".into()).into());
        }
        // Control admission keeps the online/offline decision stable. Reuse the
        // already-controlled role path rather than trying to acquire this gate again.
        if let ClientMessage::SetMemberRole {
            target_user_id,
            role,
            ..
        } = command
        {
            let new_role = *role;
            let room_lock = self.get_room(room_id)?;
            let room = room_lock.read().await;
            Self::participant_for_sender(&room, participant_id, expected_sender)?;
            let online = room
                .participants
                .contains_key(&ParticipantId::from(target_user_id.as_uuid()));
            drop(room);
            if online {
                self.set_participant_role_controlled(
                    room_id,
                    participant_id,
                    expected_sender,
                    &ParticipantId::from(target_user_id.as_uuid()),
                    new_role,
                    control.ok_or_else(|| {
                        Refusal::Unavailable("Room control is unavailable".into())
                    })?,
                )
                .await?;
                return send(
                    &self.metrics,
                    expected_sender,
                    &ServerMessage::SocialResponse {
                        request_id: request_id.to_string(),
                        response: SocialResponse::SetMemberRole { updated: true },
                    },
                );
            }
        }
        let room_lock = self.get_room(room_id)?;
        let mut room = room_lock.write().await;
        room.ensure_live()?;
        let actor = Self::participant_for_sender(&room, participant_id, expected_sender)?;
        let actor_role = actor.role;
        let actor_name = actor.name.clone();
        let actor_authenticated = actor.authenticated;
        match command.social_budget() {
            SocialBudget::None => {}
            SocialBudget::ChatBroadcast => {
                if !room.chat_broadcasts.reserve(std::time::Instant::now()) {
                    return Err(Refusal::RateLimited("Room chat rate limit exceeded".into()).into());
                }
            }
            SocialBudget::AdminMutation => {
                if !room.admin_mutations.reserve(std::time::Instant::now()) {
                    return Err(
                        Refusal::RateLimited("Room requests are rate limited".into()).into(),
                    );
                }
            }
        }
        // Each arm hands the held room to its handler, which gives it up when
        // it returns.
        let request = SocialRequest {
            room_id,
            participant_id,
            expected_sender,
            room_lock: &room_lock,
            actor_role,
            actor_name,
            actor_authenticated,
        };
        let response = match command {
            ClientMessage::GetChatHistory {
                before,
                after,
                around,
                resume,
                q,
                limit,
                ..
            } => {
                let query = history::HistoryQuery {
                    before: before.clone(),
                    after: after.clone(),
                    around: *around,
                    resume: *resume,
                    q: q.clone(),
                    limit: *limit,
                };
                self.chat_history(&request, room, query).await?
            }
            ClientMessage::MarkChatRead { message_id, .. } => {
                self.mark_chat_read(&request, room, message_id).await?
            }
            ClientMessage::SetRoomHistory { retention_days, .. } => {
                self.set_room_history(&request, room, *retention_days)
                    .await?
            }
            ClientMessage::SetChatPreferences {
                allow_private_messages,
                ignored_participant_ids,
                ..
            } => {
                self.set_chat_preferences(
                    &request,
                    room,
                    *allow_private_messages,
                    ignored_participant_ids,
                )
                .await?
            }
            ClientMessage::ChangeNickname { nickname, .. } => {
                self.change_nickname(&request, room, nickname)?
            }
            ClientMessage::SetChatStyle { chat_style, .. } => {
                self.set_chat_style(&request, room, chat_style).await?
            }
            ClientMessage::EditChatMessage {
                message_id,
                content,
                expected_revision,
                ..
            } => {
                let edit = history::EditRequest {
                    content: content.clone(),
                    expected_revision: *expected_revision,
                };
                self.edit_chat_message(&request, room, message_id, edit)
                    .await?
            }
            ClientMessage::GetPinnedMessages { .. } => {
                self.pinned_messages(&request, room, None).await?
            }
            ClientMessage::SetPinnedMessage {
                message_id, pinned, ..
            } => {
                self.pinned_messages(&request, room, Some((message_id, *pinned)))
                    .await?
            }
            ClientMessage::RemoveChatMessage { message_id, .. } => {
                self.remove_chat_message(&request, room, message_id).await?
            }
            ClientMessage::ReactToMessage {
                message_id, emoji, ..
            } => {
                self.react_to_message(&request, room, message_id, emoji)
                    .await?
            }
            ClientMessage::ListRoomBans { offset, .. } => {
                self.list_room_bans(&request, room, *offset).await?
            }
            ClientMessage::RemoveRoomBan { ban_id, .. } => {
                self.remove_room_ban(&request, room, ban_id).await?
            }
            ClientMessage::ListRoomMembers { offset, .. } => {
                self.list_room_members(&request, room, *offset).await?
            }
            ClientMessage::SetMemberRole {
                target_user_id,
                role,
                ..
            } => {
                self.set_member_role(&request, room, target_user_id, *role)
                    .await?
            }
            ClientMessage::ReportParticipant {
                target_participant_id,
                reason,
                ..
            } => {
                self.report_participant(&request, room, target_participant_id, reason)
                    .await?
            }
            ClientMessage::ListRoomReports { offset, .. } => {
                self.list_room_reports(&request, room, *offset).await?
            }
            ClientMessage::ResolveRoomReport {
                report_id, status, ..
            } => {
                self.resolve_room_report(&request, room, report_id, *status)
                    .await?
            }
            ClientMessage::ListModerationEvents { offset, .. } => {
                self.list_moderation_events(&request, room, *offset).await?
            }
            _ => return Err(Refusal::NotFound("Unknown request".into()).into()),
        };
        if let Some(control) = &control {
            control.release();
        }
        send(
            &self.metrics,
            expected_sender,
            &ServerMessage::SocialResponse {
                request_id: request_id.to_string(),
                response,
            },
        )
    }
}
