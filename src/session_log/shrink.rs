//! Cut a record to its size limit. A JSON record stays valid JSON, because its long strings are
//! cut and not the record (#2908).

use serde_json::{Value, json};

const CUT_MARK: &str = "…[cut]";
/// Below this string length, cutting strings more saves too little.
const MIN_STRING: usize = 16;

/// `content` in `max` bytes at most.
pub(crate) fn to_max(content: String, max: usize) -> String {
    if content.len() <= max {
        return content;
    }
    match serde_json::from_str::<Value>(&content) {
        Ok(value @ (Value::Object(_) | Value::Array(_) | Value::String(_))) => {
            shrink_json(&value, &content, max)
        }
        _ => head(&content, max).to_string(),
    }
}

/// The start of `text`, `max` bytes at most, that ends on a character boundary.
fn head(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}

fn shrink_json(value: &Value, content: &str, max: usize) -> String {
    let cut = |limit: usize| {
        let mut smaller = value.clone();
        cut_strings(&mut smaller, limit);
        smaller.to_string()
    };
    // With many fields, short strings do not make the record fit.
    largest(MIN_STRING, max, max, cut).unwrap_or_else(|| {
        let start = |length| json!({"truncated": true, "head": head(content, length)}).to_string();
        largest(0, max, max, start).unwrap_or_else(|| head("{}", max).to_string())
    })
}

/// The text that `make` gives for the largest length from `low` to `high` that has `max` bytes at
/// most, or `None` when the text for `low` is longer.
fn largest(low: usize, high: usize, max: usize, make: impl Fn(usize) -> String) -> Option<String> {
    let mut best = make(low);
    if best.len() > max {
        return None;
    }
    let (mut low, mut high) = (low, high);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        let text = make(middle);
        if text.len() <= max {
            (low, best) = (middle, text);
        } else {
            high = middle - 1;
        }
    }
    Some(best)
}

fn cut_strings(value: &mut Value, limit: usize) {
    match value {
        Value::Object(fields) => fields.values_mut().for_each(|v| cut_strings(v, limit)),
        Value::Array(items) => items.iter_mut().for_each(|v| cut_strings(v, limit)),
        Value::String(text) if text.len() > limit + CUT_MARK.len() => {
            *text = format!("{}{CUT_MARK}", head(text, limit));
        }
        _ => {}
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_long_string_is_cut_and_the_other_fields_stay() {
        let content = json!({"stdout": "x".repeat(500), "code": 1}).to_string();
        let cut: Value = serde_json::from_str(&to_max(content, 100)).unwrap();
        assert_eq!(cut["code"], 1);
        assert!(cut["stdout"].as_str().unwrap().ends_with(CUT_MARK));
    }

    #[test]
    fn a_long_plain_string_result_stays_json_and_uses_the_limit() {
        let content = Value::String("y".repeat(20_000)).to_string();
        let cut = to_max(content, 16_384);
        assert!(serde_json::from_str::<Value>(&cut).is_ok());
        assert!((16_000..=16_384).contains(&cut.len()), "{}", cut.len());
    }

    #[test]
    fn many_strings_just_over_a_small_limit_keep_the_record_structure() {
        let mut fields: Vec<String> = vec!["s".repeat(17); 700];
        fields.push("x".repeat(20_000));
        let cut: Value = serde_json::from_str(&to_max(json!(fields).to_string(), 16_384)).unwrap();
        assert_eq!(cut.as_array().map(Vec::len), Some(701));
    }

    #[test]
    fn a_record_of_many_fields_keeps_the_start_of_its_text() {
        let content = json!((0..200).collect::<Vec<u32>>()).to_string();
        let cut: Value = serde_json::from_str(&to_max(content, 80)).unwrap();
        assert_eq!(cut["truncated"], true);
    }

    proptest! {
        #[test]
        fn a_json_record_stays_json_and_in_the_limit(
            fields in prop::collection::btree_map("[a-z]{1,4}", "\\PC{0,200}", 0..6),
            max in 40usize..400,
        ) {
            let cut = to_max(serde_json::to_string(&fields).unwrap(), max);
            prop_assert!(cut.len() <= max);
            prop_assert!(serde_json::from_str::<Value>(&cut).is_ok(), "{}", cut);
        }
    }
}
