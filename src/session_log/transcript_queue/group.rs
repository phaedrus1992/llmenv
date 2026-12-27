//! Tool events that follow each other become one record (#4183).

use std::path::Path;

use serde_json::json;

use super::cursor::Cursor;
use super::line::Line;

/// The longest text of a group. One event that is longer goes out alone.
const MAX_GROUP_BYTES: usize = 16 * 1024;
const TOOL_ROLE: &str = "tool";

/// The next record of a queue file, and whether it can go out now.
#[derive(Debug)]
pub(crate) enum Group {
    /// The group can grow, so it stays in the file.
    Waiting,
    /// The record, and the byte after its last event.
    Ready(Box<Line>, u64),
}

impl Group {
    /// The record that starts with `first`, which ends at `first_end`. A group is ready when the
    /// next event does not fit into it, or when its oldest event is `age` seconds old at `now`.
    /// `until` is the end of a record that was on its way: the same events make it again.
    ///
    /// # Errors
    /// The queue file cannot be read.
    pub(crate) fn collect(
        cursor: &Cursor,
        queue: &Path,
        (first, first_end): (Line, u64),
        until: Option<u64>,
        now: i64,
        age: i64,
    ) -> anyhow::Result<Self> {
        if first.event.role != TOOL_ROLE {
            return Ok(Self::Ready(Box::new(first), first_end));
        }
        let old = age <= 0
            || first
                .event
                .ts
                .parse::<jiff::Timestamp>()
                .map_or(true, |at| now.saturating_sub(at.as_second()) >= age);
        let mut ahead = cursor.clone();
        ahead.advance(first_end);
        let mut members = vec![first];
        let mut bytes = part(&members[0]).len();
        let mut end = first_end;
        let mut closed = false;
        while until.is_none_or(|until| end < until) {
            let Some((line, line_end)) = ahead.next(queue)? else {
                break;
            };
            let size = part(&line).len() + 1;
            if line.event.role != TOOL_ROLE || bytes + size > MAX_GROUP_BYTES {
                closed = true;
                break;
            }
            bytes += size;
            end = line_end;
            ahead.advance(line_end);
            members.push(line);
        }
        if until.is_none() && !closed && !old && bytes < MAX_GROUP_BYTES {
            return Ok(Self::Waiting);
        }
        Ok(Self::Ready(Box::new(join(members)), end))
    }
}

/// The text of one event in a group: time, tool, kind, and content.
fn part(line: &Line) -> String {
    let event = &line.event;
    let kind = serde_json::to_value(event.kind).unwrap_or_default();
    format!(
        "[{} {} {}] {}",
        event.ts,
        event.tool_name.as_deref().unwrap_or(TOOL_ROLE),
        kind.as_str().unwrap_or_default(),
        event.content
    )
}

/// One event goes out as it is. More events become one record with the text of each.
fn join(mut members: Vec<Line>) -> Line {
    if members.len() == 1 {
        return members.remove(0);
    }
    let text: Vec<String> = members.iter().map(part).collect();
    let mut names: Vec<&str> = Vec::new();
    for name in members.iter().filter_map(|m| m.event.tool_name.as_deref()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let tool_name = (!names.is_empty()).then(|| names.join(","));
    let tokens = members
        .iter()
        .filter_map(|m| m.event.tokens)
        .reduce(u64::saturating_add);
    let count = members.len();
    let last = members.last().map(|m| m.event.ts.clone());
    let mut record = members.swap_remove(0);
    record.event.fields = json!({
        "grouped": true,
        "events": count,
        "first_event_time": record.event.ts,
        "last_event_time": last,
    });
    record.event.trace_fields = None;
    record.event.tool_name = tool_name;
    record.event.tokens = tokens;
    record.event.content = text.join("\n");
    record
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
