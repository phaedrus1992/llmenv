//! The transcript queue in `llmenv doctor`: what waits, and for which server.

use url::Url;

use crate::config::Config;
use crate::session_log::transcript_queue::backlog::Backlog;
use crate::session_log::transcript_queue::drain::clients;
use crate::session_log::transcript_queue::outage::age_text;

/// Print the queue check. Prints nothing when the queue is empty and the old key is not set.
pub(super) fn run_doctor_transcript_queue(use_color: bool, config: &Config) {
    let warn = |text: String| eprintln!("{} {text}", crate::cli::doctor_warning(use_color));
    let log = config.session_log_resolved();
    if log.transcript.is_some_and(|t| t.queue) {
        warn(
            "session log: session_log.transcript.queue has no effect since 3.16.0, so you can \
             remove it"
                .to_string(),
        );
    }
    let Ok(state_dir) = crate::paths::state_dir() else {
        return;
    };
    let backlog = Backlog::read(&state_dir);
    if backlog.total() == 0 {
        return;
    }
    let now = crate::hook_run::session_state::unix_now();
    let servers = clients().map(|(servers, _)| servers).unwrap_or_default();
    for (key, (events, oldest)) in &backlog.events {
        let age = age_text(oldest.map_or(0, |at| now.saturating_sub(at).max(0)));
        let host = servers
            .get(key)
            .and_then(|c| Url::parse(c.url()).ok()?.host_str().map(str::to_string));
        warn(match host {
            Some(host) => format!(
                "transcript queue: {events} events wait for {host}, the oldest queued event is \
                 {age} old"
            ),
            None => format!(
                "transcript queue: {events} events wait for a server that no memory entry names. \
                 They wait until it is in the config again, or for 7 days"
            ),
        });
    }
}
