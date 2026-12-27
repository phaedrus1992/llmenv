//! Where the events of one hook run go: the queue file of its engine session and memory server.

use std::path::PathBuf;

use serde_json::Value;

use super::append::{Appended, MAX_QUEUE_BYTES, append};
use super::line::Line;
use super::{server_key, stem};
use crate::session_log::event::SessionLogEvent;
use crate::session_log::{ScopeContext, scope_metadata_json};

const FULL_NOTICE: &str = "llmenv: the transcript queue on disk is full, so llmenv drops new tool \
     events. Fix: run `llmenv doctor` to check the memory server.";

#[derive(Debug)]
pub(crate) struct Target {
    state_dir: PathBuf,
    session: String,
    stem: String,
    project: Option<String>,
    adapter: String,
    start: Value,
}

impl Target {
    pub(crate) fn new(
        state_dir: PathBuf,
        session: &str,
        server_url: &str,
        ctx: &ScopeContext,
    ) -> Self {
        Self {
            state_dir,
            session: session.to_string(),
            stem: stem(session, &server_key(server_url)),
            project: ctx.project.clone(),
            adapter: ctx.adapter.clone(),
            start: scope_metadata_json(ctx),
        }
    }

    /// Append `ev` to the queue and start the sender. A failure never fails the hook: the agent
    /// gets one notice for each session.
    pub(crate) fn push(&self, ev: &SessionLogEvent) {
        let line = Line {
            session: self.session.clone(),
            event: ev.clone(),
            project: self.project.clone(),
            adapter: self.adapter.clone(),
            start: self.start.clone(),
        };
        match append(&self.state_dir, &self.stem, line, MAX_QUEUE_BYTES) {
            Ok(Appended::Written) => self.start_sender(),
            Ok(Appended::Full) => self.notice_once("full", FULL_NOTICE),
            Err(e) => {
                tracing::error!("cannot queue a transcript event: {e:#}");
                self.notice_once(
                    "unwritable",
                    "llmenv: the transcript queue cannot be written, so this session loses \
                     transcript records. Fix: run `llmenv doctor` to check the state folder.",
                );
            }
        }
    }

    fn start_sender(&self) {
        // The event is on disk, so the next one tries again when the start fails.
        let _started = crate::session_log::queue::start_drainer(&self.state_dir);
    }

    /// One notice of `kind` for each session. When the marker cannot be written, the notice
    /// repeats.
    fn notice_once(&self, kind: &str, notice: &str) {
        let marker = self
            .state_dir
            .join(format!("transcript-queue-{kind}-{}.notice", self.stem));
        let first = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker);
        if first.is_err_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists) {
            return;
        }
        crate::agent_notice::record_logged(notice.to_string());
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::session_log::transcript_queue::folder;
    use crate::session_log::transcript_queue::line::tests::line;

    fn target(state: PathBuf) -> Target {
        let ctx = ScopeContext {
            tags: vec!["rust".into()],
            bundles: Vec::new(),
            project: Some("p".into()),
            cwd: "/tmp".into(),
            adapter: "claude_code".into(),
            llmenv_version: "3.0.0".into(),
            claude_code_version: String::new(),
        };
        Target::new(state, "s1", "https://u:secret@icm.example/mcp", &ctx)
    }

    #[test]
    fn a_pushed_event_waits_in_the_queue_of_its_session_and_server() {
        let state = tempfile::tempdir().unwrap();
        // A held drain lock stands for a sender that runs, so the test starts no process.
        let _sender = crate::hook_run::session_state::try_lock_state_file(
            state.path(),
            "transcript-drain",
            "test",
        )
        .unwrap()
        .unwrap();
        target(state.path().to_path_buf()).push(&line("ls").event);
        let files: Vec<_> = std::fs::read_dir(folder(state.path()))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1);
        let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("s1-") && !name.contains("secret"),
            "{name}"
        );
        let text = std::fs::read_to_string(&files[0]).unwrap();
        assert!(text.contains("\"session\":\"s1\"") && !text.contains("secret"));
    }

    #[test]
    fn a_queue_that_cannot_be_written_gives_one_notice_and_no_error() {
        let state = tempfile::tempdir().unwrap();
        std::fs::write(folder(state.path()), "a file, not a folder").unwrap();
        let target = target(state.path().to_path_buf());
        target.push(&line("ls").event);
        target.push(&line("ls").event);
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert_eq!(notices.matches("cannot be written").count(), 1, "{notices}");
    }
}
