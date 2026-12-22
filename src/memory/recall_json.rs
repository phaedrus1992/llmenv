//! The JSON form of an `icm_memory_recall` reply (icm 0.11.5 and later, #3368).
//!
//! The text form changes its layout between icm releases, and it has no record ids. The JSON
//! form gives each record its id, so a reader does not have to parse free text.

use serde::{Deserialize, Deserializer, Serialize};

mod error;
pub(crate) use error::RecallJsonError;

/// The value of the recall `format` argument that asks icm for the JSON form.
pub(crate) const FORMAT: &str = "json";

/// The recall `max_tokens` budget for a call that reads a whole set of records. icm clamps
/// `limit` to 20 without a budget. With a budget it returns as many records as fit, and allows a
/// `limit` of up to [`BUDGET_MAX_LIMIT`] (icm-v0.11.5, `crates/icm-mcp/src/tools.rs`, #3419).
/// 32000 is the largest budget icm accepts.
pub(crate) const MAX_TOKENS: u32 = 32_000;

/// The largest recall `limit` that icm honors when the call gives [`MAX_TOKENS`].
pub(crate) const BUDGET_MAX_LIMIT: u32 = 200;

/// One record of a JSON recall reply. icm adds more fields, such as `score`, `bm25`, and
/// `related_ids`; a reader that does not need them ignores them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct RecallRecord {
    /// The icm record id. It is never blank.
    pub id: String,
    pub topic: String,
    pub summary: String,
    /// The icm importance level, such as `high`, as icm spells it.
    pub importance: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// How much icm still values the record. It falls with time, and slower when recalls use it.
    #[serde(default, deserialize_with = "lenient")]
    pub weight: Option<f64>,
    /// The time of the first write, as RFC 3339 text.
    #[serde(default, deserialize_with = "lenient")]
    pub created_at: Option<String>,
    /// The time of the last write, as RFC 3339 text. A recall does not change it.
    #[serde(default, deserialize_with = "lenient")]
    pub updated_at: Option<String>,
    /// The verbatim text stored with the record. icm cuts it at 2048 bytes in a reply.
    #[serde(default, deserialize_with = "lenient")]
    pub raw_excerpt: Option<String>,
    /// The full size of `raw_excerpt`, which icm sends only when it cut the text.
    #[serde(default, deserialize_with = "lenient")]
    pub raw_excerpt_bytes: Option<u64>,
}

/// The size in bytes at which icm cuts an excerpt in a reply (`MAX_RAW_IN_RECALL` in
/// `crates/icm-mcp/src/tools.rs`).
const EXCERPT_CUT_BYTES: usize = 2048;

impl RecallRecord {
    /// Whether the reply possibly holds only a part of the excerpt. A backup of the record is then
    /// not complete, so nothing may delete it.
    pub(crate) fn excerpt_is_cut(&self) -> bool {
        self.raw_excerpt_bytes.is_some()
            || self
                .raw_excerpt
                .as_ref()
                .is_some_and(|raw| raw.len() >= EXCERPT_CUT_BYTES)
    }

    /// Whether `other` is the same record with the same content. The weight and the score change
    /// without a write, so they do not count.
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        self.id == other.id
            && self.topic == other.topic
            && self.summary == other.summary
            && self.importance == other.importance
            && self.raw_excerpt == other.raw_excerpt
            && self.updated_at == other.updated_at
    }
}

/// Read an optional field, and read a value of another type as absent. The hooks need only the
/// text of a record, so a changed extra field must not make the whole reply unreadable.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

/// The records of a JSON recall reply, in icm's rank order.
///
/// icm can append an advisory line after the list, so only the first JSON value is read.
///
/// # Errors
/// The reply is empty, is cut off inside the list, does not start with a JSON array, or holds an
/// element that is not a record with a non-blank `id`, a `topic`, a `summary`, and an
/// `importance`.
pub(crate) fn parse(body: &str) -> Result<Vec<RecallRecord>, RecallJsonError> {
    let body = body.trim_start();
    let first = serde_json::Deserializer::from_str(body)
        .into_iter::<Vec<serde_json::Value>>()
        .next();
    let values = match first {
        Some(Ok(values)) => values,
        Some(Err(e)) if e.is_eof() => {
            return Err(RecallJsonError::CutOff {
                bytes: body.len(),
                reason: e.to_string(),
            });
        }
        Some(Err(e)) => {
            // The notice carries no reply text. The log gets its first characters, with control
            // characters replaced so one reply cannot forge a log line (#3508).
            let sample: String = body
                .chars()
                .take(24)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            tracing::error!(reply_start = %sample, reason = %e, "icm recall reply is not a JSON list");
            return Err(RecallJsonError::NotAList {
                reason: e.to_string(),
            });
        }
        None => return Err(RecallJsonError::Empty),
    };
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| record(index, value))
        .collect()
}

/// The field names of a record, or its JSON type, for an error that must not quote memory text.
fn shape(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let keys: Vec<&str> = map.keys().map(String::as_str).collect();
            format!("an object with the fields [{}]", keys.join(", "))
        }
        serde_json::Value::Array(_) => "an array".to_string(),
        serde_json::Value::String(_) => "a string".to_string(),
        serde_json::Value::Number(_) => "a number".to_string(),
        serde_json::Value::Bool(_) => "a boolean".to_string(),
        serde_json::Value::Null => "null".to_string(),
    }
}

fn record(index: usize, value: serde_json::Value) -> Result<RecallRecord, RecallJsonError> {
    let bad = |reason: String, value: &serde_json::Value| RecallJsonError::BadRecord {
        index,
        reason,
        shape: shape(value),
    };
    let mut parsed = RecallRecord::deserialize(&value).map_err(|e| bad(e.to_string(), &value))?;
    let excerpt = value.get("raw_excerpt").unwrap_or(&serde_json::Value::Null);
    if parsed.raw_excerpt.is_none() && !excerpt.is_null() {
        // An excerpt that this reader cannot read counts as cut, so the record is never deleted.
        parsed.raw_excerpt_bytes.get_or_insert(0);
    }
    if value
        .get("raw_excerpt_bytes")
        .is_some_and(|size| !size.is_null())
    {
        // icm sends the size only for an excerpt that it cut, so a size of another type counts too.
        parsed.raw_excerpt_bytes.get_or_insert(0);
    }
    if parsed.id.trim().is_empty() {
        return Err(bad("the id is blank".to_string(), &value));
    }
    Ok(parsed)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
