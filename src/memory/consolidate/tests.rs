//! Tests of a whole merge and its restore against a fake icm server.

use super::*;
use crate::memory::test_server::{FakeIcm, record};

const TOPIC: &str = "context-p";

async fn icm_with(count: usize) -> FakeIcm {
    let records = (0..count).map(|n| {
        let days = 100 - i64::try_from(n).unwrap();
        record(&format!("r{n}"), TOPIC, "medium", days)
    });
    FakeIcm::start(records.collect()).await
}

/// A model that answers each prompt with a short text.
async fn short(_prompt: String) -> anyhow::Result<String> {
    Ok("merged".to_string())
}

fn the_backup(state: &Path) -> Backup {
    let dir = std::fs::read_dir(state.join("memory-backups")).unwrap();
    let paths: Vec<_> = dir.map(|e| e.unwrap().path()).collect();
    assert_eq!(paths.len(), 1);
    Backup::read(&paths[0]).unwrap()
}

#[tokio::test]
async fn a_preview_changes_nothing() {
    let icm = icm_with(5).await;
    let preview = prepare(&icm.client(), TOPIC, 2, short).await.unwrap();
    assert_eq!(preview.records(), 4);
    let text = preview.text();
    assert!(
        text.starts_with("Topic context-p: read 5 of 5 records."),
        "{text}"
    );
    assert!(
        text.contains("--- chunk 2: 2 records become this summary ---\nmerged"),
        "{text}"
    );
    assert_eq!(icm.ids().len(), 5);
    assert!(icm.calls("icm_memory_consolidate").is_empty());
}

#[tokio::test]
async fn an_applied_merge_can_be_restored() {
    let icm = icm_with(4).await;
    let client = icm.client();
    let before = icm.summaries();
    let state = tempfile::tempdir().unwrap();
    let preview = prepare(&client, TOPIC, 2, async |prompt: String| {
        Ok(if prompt.contains("text of r0") {
            "one"
        } else {
            "two"
        }
        .to_string())
    })
    .await
    .unwrap();
    apply(&client, TOPIC, &preview, state.path()).await.unwrap();
    assert_eq!(icm.summaries(), ["one", "two"]);

    let later = tempfile::tempdir().unwrap();
    let out = restore::restore(&client, &the_backup(state.path()), later.path())
        .await
        .unwrap();
    assert_eq!((out.stored, out.failed), (4, 0));
    let mut after = icm.summaries();
    after.sort();
    assert_eq!(after, before);

    let again = restore::restore(&client, &the_backup(state.path()), later.path())
        .await
        .unwrap();
    assert_eq!(again.stored, 0, "a second restore adds no copy");
    assert_eq!(icm.ids().len(), 4);
}

#[tokio::test]
async fn a_chunk_with_a_changed_or_missing_record_is_not_merged() {
    for change in ["edit", "hide", "raise"] {
        let icm = icm_with(4).await;
        let client = icm.client();
        let state = tempfile::tempdir().unwrap();
        let preview = prepare(&client, TOPIC, 2, short).await.unwrap();
        match change {
            "edit" => icm.set("r1", "summary", serde_json::json!("new text")),
            "hide" => icm.hide("r1"),
            _ => icm.set("r1", "importance", serde_json::json!("critical")),
        }
        let err = apply(&client, TOPIC, &preview, state.path())
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "1 chunk(s) have no confirmed merge",
            "{change}"
        );
        assert_eq!(icm.ids(), ["r0", "r1", "new-1"], "{change}");
    }
}

#[tokio::test]
async fn a_failed_backup_stops_the_merge_before_the_first_change() {
    let icm = icm_with(4).await;
    let client = icm.client();
    let state = tempfile::tempdir().unwrap();
    std::fs::write(state.path().join("memory-backups"), "").unwrap();
    let preview = prepare(&client, TOPIC, 2, short).await.unwrap();
    assert!(apply(&client, TOPIC, &preview, state.path()).await.is_err());
    assert!(icm.calls("icm_memory_consolidate").is_empty());
}

#[tokio::test]
async fn a_chunk_without_a_summary_is_named_and_the_others_continue() {
    let icm = icm_with(4).await;
    let client = icm.client();
    let state = tempfile::tempdir().unwrap();
    let preview = prepare(&client, TOPIC, 2, async |prompt: String| {
        anyhow::ensure!(!prompt.contains("text of r0"), "the model failed");
        Ok("ok".to_string())
    })
    .await
    .unwrap();
    assert_eq!(preview.failed, ["chunk 1: skipped, the model failed"]);
    let err = apply(&client, TOPIC, &preview, state.path())
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "1 chunk(s) have no confirmed merge");
    assert_eq!(icm.ids(), ["r0", "r1", "new-1"]);
}

#[tokio::test]
async fn a_small_topic_never_calls_the_model() {
    let icm = icm_with(3).await;
    let preview = prepare(&icm.client(), TOPIC, 2, async |_: String| {
        anyhow::bail!("the model must not run")
    })
    .await
    .unwrap();
    assert!(preview.chunks.is_empty() && preview.failed.is_empty());
    preview.finish().unwrap();
    let failed = Preview {
        failed: vec!["chunk 1: skipped".into()],
        ..Preview::default()
    };
    assert!(failed.finish().is_err());
}

#[tokio::test]
async fn a_partial_read_and_an_unknown_topic_are_named() {
    let icm = icm_with(5).await;
    icm.hide("r4");
    let preview = prepare(&icm.client(), TOPIC, 2, short).await.unwrap();
    let text = preview.text();
    assert!(
        text.starts_with("Topic context-p: read 4 of 5 records."),
        "{text}"
    );
    assert!(text.contains("run the command again"), "{text}");
    let err = prepare(&icm.client(), "Context-p", 2, short)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no topic \"Context-p\""), "{err}");
}

#[tokio::test]
async fn a_summary_cannot_send_a_terminal_escape() {
    let icm = icm_with(4).await;
    let preview = prepare(&icm.client(), TOPIC, 2, async |_: String| {
        Ok("a\u{1b}[2J\nb".to_string())
    })
    .await
    .unwrap();
    let text = preview.text();
    assert!(!text.contains('\u{1b}'), "{text:?}");
    assert!(text.contains("\nb"), "{text:?}");
}

// The model error can hold the raw output of a child process.
#[tokio::test]
async fn a_model_error_cannot_send_a_terminal_escape() {
    let icm = icm_with(4).await;
    let preview = prepare(&icm.client(), TOPIC, 2, async |_: String| {
        anyhow::bail!("bad\u{1b}[2J")
    })
    .await
    .unwrap();
    assert_eq!(preview.failed.len(), 2);
    assert!(!preview.text().contains('\u{1b}'), "{:?}", preview.text());
}

// The owner approves what the preview shows, so the stored text must be the shown text.
#[tokio::test]
async fn the_stored_summary_is_the_shown_summary() {
    let icm = icm_with(4).await;
    let client = icm.client();
    let state = tempfile::tempdir().unwrap();
    let preview = prepare(&client, TOPIC, 2, async |_: String| {
        Ok("a\u{e0041}\u{200b}\r\nb\u{1b}[2J".to_string())
    })
    .await
    .unwrap();
    apply(&client, TOPIC, &preview, state.path()).await.unwrap();
    assert_eq!(icm.summaries(), ["a\nb[2J", "a\nb[2J"]);
}

#[test]
fn a_backup_of_another_server_is_refused() {
    ensure_same_server(None, "http://a/").unwrap();
    ensure_same_server(Some("http://a/"), "http://a/").unwrap();
    let err = ensure_same_server(Some("http://b/"), "http://a/").unwrap_err();
    let err = err.to_string();
    assert!(err.contains("from the memory server http://b/"), "{err}");
    assert!(err.contains("--other-server"), "{err}");
}

#[test]
fn the_command_line_rejects_flags_that_do_not_fit() {
    use clap::Parser as _;
    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: ConsolidateArgs,
    }
    let parse = |line: &str| Cli::try_parse_from(format!("x {line}").split_whitespace());
    let args = parse("topic").map(|c| c.args).unwrap();
    assert_eq!((args.apply, args.yes, args.chunk_size), (false, false, 20));
    assert!(parse("topic --apply --yes --chunk-size 2").is_ok());
    let restore = parse("--restore /b.json").map(|c| c.args).unwrap();
    assert_eq!(restore.topic, None);
    for bad in [
        "",
        "topic --yes",
        "topic --other-server",
        "topic --chunk-size 1",
        "topic --chunk-size 101",
        "topic --restore /b.json",
        "--restore /b.json --apply",
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
}
