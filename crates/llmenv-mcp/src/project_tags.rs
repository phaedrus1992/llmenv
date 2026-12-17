//! Top-level `mcp:` entries that only a project tag selects (#4458).
//!
//! The resolver selects top-level `mcp:` entries with the non-project tags only (#696), so such
//! an entry never reaches the rendered config. A bundle-level `mcp:` entry honors project tags.

use std::collections::BTreeSet;

use llmenv_config::McpServer;

/// Entries whose `when` tags match a project tag and match no non-project tag.
fn project_only_entries<'a>(
    servers: &'a [McpServer],
    host_tags: &BTreeSet<String>,
    all_tags: &BTreeSet<String>,
) -> Vec<&'a McpServer> {
    servers
        .iter()
        .filter(|s| !s.when.iter().any(|t| host_tags.contains(t)))
        .filter(|s| s.when.iter().any(|t| all_tags.contains(t)))
        .collect()
}

/// The warning text for one entry.
fn message(server: &McpServer) -> String {
    format!(
        "top-level mcp entry \"{name}\" is never active: its `when` tags ({tags}) come only from a \
         project `.llmenv.yaml`, and a top-level `mcp:` entry ignores project tags (#696). Declare \
         the server in a bundle's `mcp:` list and select that bundle with `when:` instead.",
        name = server.name,
        tags = server.when.join(", "),
    )
}

/// One `prefix`-led warning line for each top-level `mcp:` entry that only a project tag selects.
/// `host_tags` are the non-project tags, and `all_tags` are every active tag.
pub fn project_only_warnings(
    servers: &[McpServer],
    host_tags: &BTreeSet<String>,
    all_tags: &BTreeSet<String>,
    prefix: &str,
) -> Vec<String> {
    project_only_entries(servers, host_tags, all_tags)
        .into_iter()
        .map(|server| format!("{prefix} {}", message(server)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(name: &str, when: &[&str]) -> McpServer {
        McpServer {
            name: name.into(),
            when: when.iter().map(|t| (*t).to_string()).collect(),
            ..Default::default()
        }
    }

    fn tags(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|t| (*t).to_string()).collect()
    }

    #[test]
    fn flags_entry_selected_only_by_a_project_tag() {
        let servers = [server("forgejo", &["forgejo"])];
        let found = project_only_entries(&servers, &tags(&["home"]), &tags(&["home", "forgejo"]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "forgejo");
    }

    #[test]
    fn ignores_entry_that_a_host_tag_selects() {
        let servers = [server("a", &["home", "forgejo"])];
        let found = project_only_entries(&servers, &tags(&["home"]), &tags(&["home", "forgejo"]));
        assert!(found.is_empty());
    }

    #[test]
    fn ignores_entry_no_active_tag_selects() {
        let servers = [server("a", &["other"])];
        let found = project_only_entries(&servers, &tags(&["home"]), &tags(&["home", "forgejo"]));
        assert!(found.is_empty());
    }

    #[test]
    fn ignores_entry_with_no_tags() {
        let servers = [server("a", &[])];
        let found = project_only_entries(&servers, &tags(&["home"]), &tags(&["home"]));
        assert!(found.is_empty());
    }

    #[test]
    fn message_names_the_entry_and_the_bundle_form() {
        let text = message(&server("forgejo", &["forgejo"]));
        assert!(text.contains("\"forgejo\""));
        assert!(text.contains("bundle"));
    }

    #[test]
    fn each_warning_line_starts_with_the_prefix() {
        let servers = [server("forgejo", &["forgejo"])];
        let lines = project_only_warnings(
            &servers,
            &tags(&["home"]),
            &tags(&["home", "forgejo"]),
            "warning:",
        );
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("warning: top-level mcp entry"),
            "{}",
            lines[0]
        );
    }
}
