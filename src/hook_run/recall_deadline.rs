//! The recall time budget lives in `llmenv-mcp`, because `McpHttpClient` holds a `Deadline`.

pub(crate) use llmenv_mcp::recall_deadline::{Cut, Deadline, within};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::adaptive::{WAVE2_CUTOFF, wave2_cutoff};

    #[test]
    fn the_fanout_cutoff_is_half_of_the_turn_budget() {
        assert_eq!(wave2_cutoff(Some(10)), Duration::from_secs(5));
        assert_eq!(wave2_cutoff(None), WAVE2_CUTOFF);
        assert_eq!(wave2_cutoff(Some(3)), WAVE2_CUTOFF);
    }
}
