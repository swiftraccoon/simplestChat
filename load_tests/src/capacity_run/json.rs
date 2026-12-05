//! Standard JSON encoding shared by measurement artifacts and the ownership journal.

use serde::Serialize;

pub(super) fn bytes(value: &impl Serialize) -> anyhow::Result<Vec<u8>> {
    Ok(serde_json::to_vec_pretty(value)?)
}
