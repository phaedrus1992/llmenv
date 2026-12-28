//! A tool result can hold content that the model never saw, and content that the record of the
//! call already holds. The session log drops both (#2908).

use serde_json::{Map, Value};

/// The tools whose result repeats the input of the call.
const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
/// The result fields of an edit tool that the input of the call holds, or that show the file.
const EDIT_ECHO: [&str; 9] = [
    "content",
    "edits",
    "newString",
    "new_source",
    "oldString",
    "originalFile",
    "original_file",
    "structuredPatch",
    "updated_file",
];
const IMAGE: &str = "[image data]";

/// `response` of the tool `tool`, without the content that the log does not keep.
pub(crate) fn strip(tool: &str, response: &Value) -> Value {
    let mut kept = response.clone();
    if EDIT_TOOLS.contains(&tool)
        && let Value::Object(fields) = &mut kept
    {
        for name in EDIT_ECHO {
            fields.remove(name);
        }
    }
    walk(&mut kept);
    kept
}

fn walk(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            strip_object(fields);
            fields.values_mut().for_each(walk);
        }
        Value::Array(items) => items.iter_mut().for_each(walk),
        Value::String(text) if text.starts_with("data:image/") => *value = IMAGE.into(),
        _ => {}
    }
}

fn strip_object(fields: &mut Map<String, Value>) {
    fields.remove("originalFile");
    if fields.get("contentNotInModelContext") == Some(&Value::Bool(true)) {
        fields.remove("content");
    }
    // The shapes of an image in a tool result: `source.type: base64` with `data`, `type: image`
    // with `data`, and `file.base64`.
    let kind = fields.get("type").and_then(Value::as_str);
    if matches!(kind, Some("base64" | "image")) && fields.get("data").is_some_and(Value::is_string)
    {
        fields.insert("data".into(), IMAGE.into());
    }
    if fields.get("base64").is_some_and(Value::is_string) {
        fields.insert("base64".into(), IMAGE.into());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_edit_result_keeps_the_result_and_drops_the_file_and_the_input() {
        let response = json!({
            "filePath": "/a.rs",
            "oldString": "a",
            "newString": "b",
            "originalFile": "whole file",
            "structuredPatch": [{"lines": ["-a", "+b"]}],
            "userModified": false,
        });
        assert_eq!(
            strip("Edit", &response),
            json!({"filePath": "/a.rs", "userModified": false})
        );
        // Another tool keeps its own `content`.
        assert_eq!(
            strip("Read", &json!({"content": "c"})),
            json!({"content": "c"})
        );
    }

    #[test]
    fn a_notebook_edit_result_drops_both_copies_of_the_notebook() {
        let response = json!({
            "cell_id": "c1",
            "new_source": "s",
            "original_file": "before",
            "updated_file": "after",
        });
        assert_eq!(strip("NotebookEdit", &response), json!({"cell_id": "c1"}));
    }

    #[test]
    fn image_data_of_each_shape_is_dropped() {
        let response = json!([
            {"type": "image", "source": {"type": "base64", "data": "AAAA"}},
            {"type": "image", "data": "BBBB"},
            {"type": "image", "file": {"base64": "CCCC"}},
            "data:image/png;base64,DDDD",
            {"type": "text", "text": "kept"},
        ]);
        let text = strip("mcp__x__screenshot", &response).to_string();
        for data in ["AAAA", "BBBB", "CCCC", "DDDD"] {
            assert!(!text.contains(data), "{text}");
        }
        assert!(text.contains("kept"), "{text}");
    }

    #[test]
    fn content_that_the_model_never_saw_is_dropped() {
        let response = json!({"contentNotInModelContext": true, "content": "x", "note": "n"});
        assert_eq!(
            strip("Bash", &response),
            json!({"contentNotInModelContext": true, "note": "n"})
        );
    }
}
