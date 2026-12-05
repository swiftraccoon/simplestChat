//! Identifiers shared by the wire protocol, the room runtime and persistence.
//!
//! Each newtype validates once at the boundary (deserialization, parsing or minting) so the rest of
//! the server never re-checks a room slug or re-parses a UUID string. On the wire every identifier
//! is a JSON string, exactly as before.

use std::borrow::Borrow;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The longest room identifier the server accepts.
pub const MAX_ROOM_ID_LEN: usize = 128;

/// A room identifier: 1 to 128 ASCII letters, digits, hyphens or underscores.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RoomId(String);

/// Why a room identifier was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidRoomId {
    #[error("room id is empty")]
    Empty,
    #[error("room id exceeds {MAX_ROOM_ID_LEN} bytes")]
    TooLong,
    #[error("room id may only use ASCII letters, digits, hyphens and underscores")]
    Character,
}

impl RoomId {
    /// Validate and wrap a room identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidRoomId> {
        let value = value.into();
        if value.is_empty() {
            return Err(InvalidRoomId::Empty);
        }
        if value.len() > MAX_ROOM_ID_LEN {
            return Err(InvalidRoomId::TooLong);
        }
        if !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(InvalidRoomId::Character);
        }
        Ok(Self(value))
    }

    /// The identifier as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What operational logs write for this room: the first eight lowercase
    /// hexadecimal characters of SHA-256 over the identifier. Identifiers are
    /// names that owners chose, and an unlisted room is found only through its
    /// identifier, so logs carry the handle instead. The same room always has
    /// the same handle and the handle does not spell the name, though a guessed
    /// name can be checked against it; two rooms can share a handle, so it
    /// narrows a search rather than proving which room it was.
    pub(crate) fn log_handle(&self) -> String {
        room_log_handle(&self.0)
    }
}

/// [`RoomId::log_handle`] of an identifier held as text: by the media layer,
/// which keys rooms by `RoomId::as_str`, and by handlers that read one from a
/// request before it becomes a `RoomId`.
pub(crate) fn room_log_handle(room_id: &str) -> String {
    hex::encode(&Sha256::digest(room_id.as_bytes())[..4])
}

impl fmt::Display for RoomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for RoomId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for RoomId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl FromStr for RoomId {
    type Err = InvalidRoomId;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl TryFrom<String> for RoomId {
    type Error = InvalidRoomId;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<RoomId> for String {
    fn from(value: RoomId) -> Self {
        value.0
    }
}

impl sqlx::Type<sqlx::Postgres> for RoomId {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <String as sqlx::Type<sqlx::Postgres>>::type_info()
    }

    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <String as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}

impl sqlx::postgres::PgHasArrayType for RoomId {
    fn array_type_info() -> sqlx::postgres::PgTypeInfo {
        <String as sqlx::postgres::PgHasArrayType>::array_type_info()
    }

    fn array_compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <String as sqlx::postgres::PgHasArrayType>::array_compatible(ty)
    }
}

impl sqlx::Encode<'_, sqlx::Postgres> for RoomId {
    fn encode_by_ref(
        &self,
        buf: &mut sqlx::postgres::PgArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        <String as sqlx::Encode<'_, sqlx::Postgres>>::encode_by_ref(&self.0, buf)
    }
}

impl sqlx::Decode<'_, sqlx::Postgres> for RoomId {
    fn decode(value: sqlx::postgres::PgValueRef<'_>) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(Self::new(
            <&str as sqlx::Decode<'_, sqlx::Postgres>>::decode(value)?,
        )?)
    }
}

// Accept documentation and explicit visibility. Configuration belongs on the
// invocation so it applies to the type and all its implementations together.
macro_rules! uuid_id {
    ($(#[doc = $doc:literal])* $visibility:vis struct $name:ident) => {
        uuid_id!(@define $(#[doc = $doc])* $visibility struct $name,
            #[derive(sqlx::Type)] #[sqlx(transparent)]);
    };
    ($(#[doc = $doc:literal])* $visibility:vis struct $name:ident, text) => {
        uuid_id!(@define $(#[doc = $doc])* $visibility struct $name,);
    };
    (@define $(#[doc = $doc:literal])* $visibility:vis struct $name:ident, $(#[$attr:meta])*) => {
        $(#[doc = $doc])*
        $(#[$attr])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        $visibility struct $name(Uuid);

        impl $name {
            /// Mint a fresh random identifier.
            pub fn random() -> Self {
                Self(Uuid::new_v4())
            }

            /// The underlying UUID.
            pub fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl From<Uuid> for $name {
            fn from(value: Uuid) -> Self {
                Self(value)
            }
        }

        impl From<$name> for Uuid {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(value).map(Self)
            }
        }
    };
}

uuid_id!(
    /// A participant: the account's subject for signed-in users, a fresh UUID for guests.
    pub struct ParticipantId,
    text
);

// Participant identifiers are stored as text (guests never have an account row), so
// the database sees the UUID's canonical string form.
impl sqlx::Type<sqlx::Postgres> for ParticipantId {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <String as sqlx::Type<sqlx::Postgres>>::type_info()
    }

    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <String as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}

impl sqlx::Encode<'_, sqlx::Postgres> for ParticipantId {
    fn encode_by_ref(
        &self,
        buf: &mut sqlx::postgres::PgArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        <String as sqlx::Encode<'_, sqlx::Postgres>>::encode(self.0.to_string(), buf)
    }
}

impl sqlx::Decode<'_, sqlx::Postgres> for ParticipantId {
    fn decode(value: sqlx::postgres::PgValueRef<'_>) -> Result<Self, sqlx::error::BoxDynError> {
        let text = <&str as sqlx::Decode<'_, sqlx::Postgres>>::decode(value)?;
        Ok(text.parse()?)
    }
}

uuid_id!(
    /// A chat message.
    pub struct MessageId
);
uuid_id!(
    /// A registered account.
    pub struct UserId
);

/// Deterministic identifiers for tests: names stay readable while the types stay real.
#[cfg(test)]
pub(crate) mod fixtures {
    use super::{MessageId, ParticipantId, RoomId};
    use mediasoup::prelude::{ConsumerId, ProducerId, TransportId};
    use uuid::Uuid;

    /// A stable UUID for a name: a literal UUID is itself, anything else is hashed
    /// (FNV-1a over two 64-bit lanes; no crate feature needed).
    fn named(name: &str) -> Uuid {
        if let Ok(literal) = Uuid::parse_str(name) {
            return literal;
        }
        let mut high: u64 = 0xcbf2_9ce4_8422_2325;
        let mut low: u64 = 0x84222325cbf29ce4;
        for byte in name.bytes() {
            high = (high ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            low = (low ^ u64::from(byte).rotate_left(3)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Uuid::from_u64_pair(high, low)
    }

    /// A room identifier that must satisfy the production grammar.
    pub(crate) fn rid(id: &str) -> RoomId {
        RoomId::new(id).expect("test room identifier follows the grammar")
    }

    /// A participant identifier derived from a readable name.
    pub(crate) fn pid(name: &str) -> ParticipantId {
        ParticipantId::from(named(name))
    }

    /// A message identifier derived from a readable name.
    pub(crate) fn mid(name: &str) -> MessageId {
        MessageId::from(named(name))
    }

    /// A mediasoup identifier derived from a readable name (the types parse UUIDs).
    fn media_id<T: std::str::FromStr>(name: &str) -> T
    where
        T::Err: std::fmt::Debug,
    {
        named(name)
            .to_string()
            .parse()
            .expect("a UUID parses as a mediasoup identifier")
    }

    /// A transport identifier derived from a readable name.
    pub(crate) fn trid(name: &str) -> TransportId {
        media_id(name)
    }

    /// A producer identifier derived from a readable name.
    pub(crate) fn prid(name: &str) -> ProducerId {
        media_id(name)
    }

    /// A consumer identifier derived from a readable name.
    pub(crate) fn coid(name: &str) -> ConsumerId {
        media_id(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_ids_follow_the_slug_grammar() {
        assert!(RoomId::new("lobby-1_A").is_ok());
        assert_eq!(RoomId::new(""), Err(InvalidRoomId::Empty));
        assert_eq!(RoomId::new("a".repeat(129)), Err(InvalidRoomId::TooLong));
        assert_eq!(
            RoomId::new("a".repeat(128)).map(|id| id.as_str().len()),
            Ok(128)
        );
        for bad in ["a b", "a/b", "ä", "a.b", "a\0"] {
            assert_eq!(RoomId::new(bad), Err(InvalidRoomId::Character), "{bad:?}");
        }
    }

    #[test]
    fn log_handles_are_stable_and_short() {
        let lobby = fixtures::rid("lobby");
        // The first eight hexadecimal characters of SHA-256 over "lobby".
        assert_eq!(lobby.log_handle(), "4b5dc076");
        assert_eq!(
            fixtures::rid("lobby").log_handle(),
            lobby.log_handle(),
            "the same id has the same handle"
        );
        assert_eq!(
            room_log_handle(lobby.as_str()),
            lobby.log_handle(),
            "the identifier's text has the same handle"
        );
        assert_eq!(fixtures::rid("lobby-2").log_handle(), "a83ec62f");
        assert_eq!(fixtures::rid("Lobby").log_handle(), "4c97a9ef");
        let longest = fixtures::rid(&"a".repeat(MAX_ROOM_ID_LEN)).log_handle();
        assert!(
            longest.len() == 8
                && longest
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "{longest}"
        );
    }

    #[test]
    fn room_ids_validate_during_deserialization() {
        let id: RoomId = serde_json::from_str("\"lobby\"").unwrap();
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"lobby\"");
        assert!(serde_json::from_str::<RoomId>("\"bad room\"").is_err());
        assert!(serde_json::from_str::<RoomId>("\"\"").is_err());
    }

    #[tokio::test]
    #[ignore = "requires a migrated disposable TEST_DATABASE_URL"]
    async fn room_ids_validate_during_sql_decoding() {
        let pool = sqlx::PgPool::connect(&std::env::var("TEST_DATABASE_URL").unwrap())
            .await
            .unwrap();
        for text in ["", "invalid/slash", "é", &"x".repeat(129), "valid-A_1"] {
            let decoded = sqlx::query_scalar::<_, RoomId>("SELECT $1::text")
                .bind(text)
                .fetch_one(&pool)
                .await;
            assert_eq!(decoded.ok(), RoomId::new(text).ok());
        }
        let valid = vec![RoomId::new("one").unwrap(), RoomId::new("two-2").unwrap()];
        for query in ["SELECT $1::text[]", "SELECT $1::varchar[]"] {
            let decoded: Vec<RoomId> = sqlx::query_scalar(query)
                .bind(&valid)
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(decoded, valid);
            let invalid = sqlx::query_scalar::<_, Vec<RoomId>>(query)
                .bind(vec!["valid", "invalid/room"])
                .fetch_one(&pool)
                .await;
            assert!(matches!(invalid, Err(sqlx::Error::ColumnDecode { .. })));
        }
    }

    #[test]
    fn private_uuid_ids_can_be_defined_where_they_are_used() {
        uuid_id!(struct LocalId, text);
        let id = LocalId::random();
        assert_eq!(
            id.to_string().parse::<LocalId>().unwrap().as_uuid(),
            id.as_uuid()
        );
    }

    #[test]
    fn uuid_identifiers_keep_their_string_form_on_the_wire() {
        let id = ParticipantId::random();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<ParticipantId>(&json).unwrap(), id);
        assert!(serde_json::from_str::<MessageId>("\"not-a-uuid\"").is_err());
        assert_eq!(
            "00000000-0000-0000-0000-000000000000"
                .parse::<UserId>()
                .unwrap()
                .as_uuid(),
            Uuid::nil()
        );
    }
}
