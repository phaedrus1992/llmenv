//! llmenv-sourced widget renderers — same stateless contract as
//! `widget.rs`'s engine-sourced renderers, reading from `StatusData` instead
//! of stdin.

use super::data::StatusData;
mod cache;
mod humanize;
mod icm;
use cache::render_cache;
use icm::render_icm;
use std::collections::BTreeMap;

#[must_use]
pub fn render_llmenv_widget(
    name: &str,
    data: &StatusData,
    cfg: Option<&llmenv_config::WidgetConfig>,
    icons: &BTreeMap<String, String>,
    use_color: bool,
    tags_drifted: bool,
) -> Option<String> {
    let raw = match name {
        "scopes" => render_scopes(data, cfg),
        "plugins" => render_plugins(data, cfg),
        "mcps" => render_mcps(data, cfg, icons, tags_drifted),
        "icm" => render_icm(data, cfg),
        "cache" => render_cache(data, cfg),
        "config_stale" => render_config_stale(data, cfg, icons),
        "throttle" => render_throttle(data, cfg, icons, tags_drifted),
        "session_log" => render_session_log(data, cfg, icons),
        "tasks" => render_tasks(data, cfg),
        _ => return None,
    };
    Some(super::finish(name, raw, cfg, None, use_color))
}

/// Suffix appended to `mcps`/`throttle` when the live active tag set has
/// drifted from the snapshot's since the last `regenerate` (#1547) — these
/// two widgets need the merged manifest to re-resolve (unlike `plugins`,
/// which live-refreshes instead, see `run_statusline`), so a drift can only
/// be flagged, not corrected, here. Empty when not drifted, so the default
/// format costs nothing in the common case. Reuses the `config_stale` icon:
/// to the user both mean the same thing — "this may not reflect the current
/// session, relaunch/regenerate to refresh."
fn stale_suffix(tags_drifted: bool, icons: &BTreeMap<String, String>) -> String {
    if !tags_drifted {
        return String::new();
    }
    let icon = icons
        .get("config_stale")
        .cloned()
        .unwrap_or_else(|| "\u{2699}\u{fe0f}".to_string()); // ⚙️
    format!(" {icon}")
}

fn render_scopes(data: &StatusData, cfg: Option<&llmenv_config::WidgetConfig>) -> String {
    let Some(scopes) = &data.scopes else {
        return String::new();
    };
    if scopes.tags.is_empty() {
        return String::new();
    }
    // Tags come from config / the status file — sanitize before display.
    let tags = scopes
        .tags
        .iter()
        .map(|t| super::sanitize(t))
        .collect::<Vec<_>>()
        .join(" · ");
    let format = cfg.and_then(|c| c.format.as_deref()).unwrap_or("{tags}");
    format.replace("{tags}", &tags)
}

fn render_plugins(data: &StatusData, cfg: Option<&llmenv_config::WidgetConfig>) -> String {
    let Some(plugins) = &data.plugins else {
        return String::new();
    };
    let format = cfg
        .and_then(|c| c.format.as_deref())
        .unwrap_or("🔌 {total}");
    format
        .replace("{total}", &plugins.total.to_string())
        .replace("{errors}", &plugins.errors.to_string())
}

fn render_mcps(
    data: &StatusData,
    cfg: Option<&llmenv_config::WidgetConfig>,
    icons: &BTreeMap<String, String>,
    tags_drifted: bool,
) -> String {
    let Some(mcps) = &data.mcps else {
        return String::new();
    };
    let format = cfg
        .and_then(|c| c.format.as_deref())
        .unwrap_or("MCP {total}{stale_icon}");
    format
        .replace("{total}", &mcps.total.to_string())
        .replace("{errors}", &mcps.errors.to_string())
        .replace("{stale_icon}", &stale_suffix(tags_drifted, icons))
}

fn render_config_stale(
    data: &StatusData,
    cfg: Option<&llmenv_config::WidgetConfig>,
    icons: &BTreeMap<String, String>,
) -> String {
    let Some(stale) = data.config_stale else {
        return String::new();
    };
    if !stale {
        return String::new();
    }
    // `{stale_icon}` resolves from the icon set (mirrors `render_session_log`'s
    // `{icon}`) so a custom `statusline.icons.config_stale` override applies
    // to the default format, not only a custom `format:` string. Defaults to
    // a gear emoji + "stale" label (matching the 🧠/🔌 widget defaults) so the
    // indicator is legible rather than a cryptic `~`. It means the loaded
    // config is out of date — relaunch to pick up changes.
    let icon = icons
        .get("config_stale")
        .cloned()
        .unwrap_or_else(|| "\u{2699}\u{fe0f}".to_string()); // ⚙️
    let format = cfg
        .and_then(|c| c.format.as_deref())
        .unwrap_or("{stale_icon} stale");
    format.replace("{stale_icon}", &icon)
}

fn render_throttle(
    data: &StatusData,
    cfg: Option<&llmenv_config::WidgetConfig>,
    icons: &BTreeMap<String, String>,
    tags_drifted: bool,
) -> String {
    // An unreadable state file or a config conflict is not "throttling off". Show it, with a label
    // that names the actual problem.
    if data.throttle_conflict.is_some() {
        let format = cfg.and_then(|c| c.format.as_deref()).unwrap_or("{raw}");
        return format
            .replace("{raw}", "throttle conflict")
            .replace("{cooldown_secs}", "")
            .replace("{reason}", "conflict");
    }
    // A state file that cannot be read keeps the format and shows the marker (#3745).
    if data.throttle_error.is_some() {
        return super::fill_unknown(cfg, "{raw}", &["{raw}", "{cooldown_secs}", "{reason}"]);
    }
    let Some(throttle) = &data.throttle else {
        return String::new();
    };
    let backend = super::sanitize(&throttle.backend); // untrusted (config)
    let raw = format!("{}: {}s", backend, throttle.cooldown_secs);
    let format = cfg
        .and_then(|c| c.format.as_deref())
        .unwrap_or("{raw}{stale_icon}");
    format
        .replace("{raw}", &raw)
        .replace("{cooldown_secs}", &throttle.cooldown_secs.to_string())
        .replace("{reason}", &backend)
        .replace("{stale_icon}", &stale_suffix(tags_drifted, icons))
}

fn render_session_log(
    data: &StatusData,
    cfg: Option<&llmenv_config::WidgetConfig>,
    icons: &BTreeMap<String, String>,
) -> String {
    let Some(entries) = data.session_log else {
        return String::new();
    };
    let icon = icons
        .get("session_log")
        .cloned()
        .unwrap_or_else(|| "📝".to_string());
    let format = cfg
        .and_then(|c| c.format.as_deref())
        .unwrap_or("{icon} {entries}");
    format
        .replace("{icon}", &icon)
        .replace("{entries}", &entries.to_string())
}

/// Task-tracker progress for the current project's open session(s):
/// `{done}`/`{total}` from the summed session progress, empty string when no
/// session is open for this project. `{current}` (the title of the task
/// currently `wip`/`waiting`) is always available for a custom format, e.g.
/// `"{done}/{total} — {current}"`, but isn't in the default.
fn render_tasks(data: &StatusData, cfg: Option<&llmenv_config::WidgetConfig>) -> String {
    let Some(tasks) = &data.tasks else {
        return String::new();
    };
    // A failed read keeps the configured format and shows the marker where the value goes, so a
    // read error never looks like no work (#3745).
    if tasks.unreadable {
        return super::fill_unknown(
            cfg,
            "\u{2611} {done}/{total}",
            &["{done}", "{total}", "{current}"],
        );
    }
    let Some(session) = tasks.session else {
        return String::new();
    };
    let current = tasks
        .current
        .as_deref()
        .map(super::sanitize) // task titles are free-form store content, not trusted config
        .unwrap_or_default();
    let format = cfg
        .and_then(|c| c.format.as_deref())
        .unwrap_or("\u{2611} {done}/{total}"); // ☑
    format
        .replace("{done}", &session.done.to_string())
        .replace("{total}", &session.total.to_string())
        .replace("{current}", &current)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::cli::statusline::UNKNOWN_MARKER;
    use crate::materialize::status_data::{
        CacheData, CountData, IcmData, ScopesData, SessionProgress, StatusData, TasksData,
        ThrottleData,
    };
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    fn icons() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("config_stale".to_string(), "◌".to_string()),
            ("config_ok".to_string(), "".to_string()),
        ])
    }

    #[test]
    fn renders_scopes_tags() {
        let data = StatusData {
            scopes: Some(ScopesData {
                tags: vec!["dev".into(), "rust".into()],
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("scopes", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "dev · rust");
    }

    #[test]
    fn renders_plugins_total() {
        let data = StatusData {
            plugins: Some(CountData {
                total: 12,
                errors: 0,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("plugins", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "🔌 12");
    }

    #[test]
    fn renders_icm_memories() {
        let data = StatusData {
            icm: Some(IcmData {
                memories: 142,
                concepts: Some(47),
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("icm", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "🧠 142");
    }

    #[test]
    fn renders_cache_prunable_bytes_humanized() {
        let data = StatusData {
            cache: Some(CacheData {
                prunable_bytes: Some(15_728_640),
                unreadable: 0,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("cache", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "15 MB");
    }

    #[test]
    fn renders_a_partial_cache_size_as_a_floor() {
        let data = StatusData {
            cache: Some(CacheData {
                prunable_bytes: Some(15_728_640),
                unreadable: 2,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("cache", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "at least 15 MB (2 unreadable)");
    }

    #[test]
    fn renders_config_stale_icon() {
        // No icon-set override for `config_stale` here (unlike the shared
        // `icons()` fixture) — this tests the true hardcoded fallback, not a
        // configured glyph.
        let data = StatusData {
            config_stale: Some(true),
            ..Default::default()
        };
        let out = render_llmenv_widget("config_stale", &data, None, &BTreeMap::new(), false, false)
            .unwrap();
        assert_eq!(out, "\u{2699}\u{fe0f} stale"); // ⚙️ stale (default)
    }

    #[test]
    fn renders_mcps_total() {
        let data = StatusData {
            mcps: Some(CountData {
                total: 7,
                errors: 0,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("mcps", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "MCP 7");
    }

    #[test]
    fn renders_throttle_backend_and_cooldown() {
        let data = StatusData {
            throttle: Some(ThrottleData {
                backend: "icm".to_string(),
                cooldown_secs: 45,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("throttle", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "icm: 45s");
    }

    #[test]
    fn renders_mcps_total_with_stale_marker_when_tags_drifted() {
        let data = StatusData {
            mcps: Some(CountData {
                total: 7,
                errors: 0,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("mcps", &data, None, &icons(), false, true).unwrap();
        assert_eq!(out, "MCP 7 ◌");
    }

    #[test]
    fn renders_throttle_with_stale_marker_when_tags_drifted() {
        let data = StatusData {
            throttle: Some(ThrottleData {
                backend: "icm".to_string(),
                cooldown_secs: 45,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("throttle", &data, None, &icons(), false, true).unwrap();
        assert_eq!(out, "icm: 45s ◌");
    }

    #[test]
    fn stale_icon_placeholder_falls_back_when_icon_missing() {
        let data = StatusData {
            mcps: Some(CountData {
                total: 7,
                errors: 0,
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("mcps", &data, None, &BTreeMap::new(), false, true).unwrap();
        assert_eq!(out, "MCP 7 \u{2699}\u{fe0f}"); // ⚙️ (default, no icon-set override)
    }

    #[test]
    fn renders_throttle_error_instead_of_off() {
        let data = StatusData {
            throttle_error: Some("parsing throttle state: /x/throttle.json".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("throttle", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "?");
    }

    #[test]
    fn renders_throttle_conflict_apart_from_an_unreadable_state() {
        let data = StatusData {
            throttle_conflict: Some("throttle: multiple entries active".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("throttle", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "throttle conflict");
    }

    #[test]
    fn renders_session_log_entry_count() {
        let data = StatusData {
            session_log: Some(8),
            ..Default::default()
        };
        let out = render_llmenv_widget("session_log", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "📝 8");
    }

    #[test]
    fn renders_scopes_empty_when_tags_list_is_empty() {
        let data = StatusData {
            scopes: Some(ScopesData { tags: vec![] }),
            ..Default::default()
        };
        let out = render_llmenv_widget("scopes", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "");
    }

    #[test]
    fn renders_cache_prunable_bytes_at_kb_and_sub_kb() {
        let data = StatusData {
            cache: Some(CacheData {
                prunable_bytes: Some(2048),
                unreadable: 0,
            }),
            ..Default::default()
        };
        assert_eq!(
            render_llmenv_widget("cache", &data, None, &icons(), false, false).unwrap(),
            "2 KB"
        );

        let data = StatusData {
            cache: Some(CacheData {
                prunable_bytes: Some(512),
                unreadable: 0,
            }),
            ..Default::default()
        };
        assert_eq!(
            render_llmenv_widget("cache", &data, None, &icons(), false, false).unwrap(),
            "512 B"
        );
    }

    #[test]
    fn renders_unknown_marker_when_cache_size_is_unreadable() {
        let data = StatusData {
            cache: Some(CacheData {
                prunable_bytes: None,
                unreadable: 0,
            }),
            ..Default::default()
        };
        assert_eq!(
            render_llmenv_widget("cache", &data, None, &icons(), false, false).unwrap(),
            UNKNOWN_MARKER
        );
        let raw = llmenv_config::WidgetConfig {
            format: Some("{prunable_raw}".to_string()),
            ..Default::default()
        };
        assert_eq!(
            render_llmenv_widget("cache", &data, Some(&raw), &icons(), false, false).unwrap(),
            UNKNOWN_MARKER
        );
    }

    #[test]
    fn renders_config_stale_empty_when_explicitly_not_stale() {
        let data = StatusData {
            config_stale: Some(false),
            ..Default::default()
        };
        let out =
            render_llmenv_widget("config_stale", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "");
    }

    #[test]
    fn config_stale_stale_icon_placeholder_falls_back_when_icon_missing() {
        // A custom `{stale_icon}` format resolves from the icon set, falling
        // back to the default gear glyph when the icon map has no entry.
        let data = StatusData {
            config_stale: Some(true),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("{stale_icon}".to_string()),
            ..Default::default()
        };
        let empty_icons = BTreeMap::new();
        let out = render_llmenv_widget(
            "config_stale",
            &data,
            Some(&cfg),
            &empty_icons,
            false,
            false,
        )
        .unwrap();
        assert_eq!(out, "\u{2699}\u{fe0f}"); // ⚙️
    }

    #[test]
    fn render_scopes_honors_custom_format() {
        let data = StatusData {
            scopes: Some(ScopesData {
                tags: vec!["dev".into()],
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("tags={tags}".to_string()),
            ..Default::default()
        };
        let out =
            render_llmenv_widget("scopes", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "tags=dev");
    }

    #[test]
    fn render_plugins_honors_custom_format() {
        let data = StatusData {
            plugins: Some(CountData {
                total: 3,
                errors: 1,
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("{total}/{errors}".to_string()),
            ..Default::default()
        };
        let out =
            render_llmenv_widget("plugins", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "3/1");
    }

    #[test]
    fn render_mcps_honors_custom_format() {
        let data = StatusData {
            mcps: Some(CountData {
                total: 5,
                errors: 2,
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("{total}/{errors}".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("mcps", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "5/2");
    }

    #[test]
    fn render_cache_honors_custom_format() {
        let data = StatusData {
            cache: Some(CacheData {
                prunable_bytes: Some(2048),
                unreadable: 0,
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("{prunable} ({prunable_raw}B)".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("cache", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "2 KB (2048B)");
    }

    #[test]
    fn render_config_stale_honors_custom_format() {
        let data = StatusData {
            config_stale: Some(true),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("STALE:{stale_icon}".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("config_stale", &data, Some(&cfg), &icons(), false, false)
            .unwrap();
        assert_eq!(out, "STALE:◌");
    }

    #[test]
    fn render_throttle_honors_custom_format() {
        let data = StatusData {
            throttle: Some(ThrottleData {
                backend: "icm".to_string(),
                cooldown_secs: 45,
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("{reason} for {cooldown_secs}s".to_string()),
            ..Default::default()
        };
        let out =
            render_llmenv_widget("throttle", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "icm for 45s");
    }

    #[test]
    fn render_session_log_honors_custom_format() {
        let data = StatusData {
            session_log: Some(8),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("entries={entries}".to_string()),
            ..Default::default()
        };
        let out =
            render_llmenv_widget("session_log", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "entries=8");
    }

    #[test]
    fn renders_tasks_unreadable_marker_even_without_a_session() {
        let data = StatusData {
            tasks: Some(TasksData {
                session: None,
                current: None,
                unreadable: true,
                sessions: Vec::new(),
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("tasks", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "\u{2611} ?/?");
    }

    #[test]
    fn renders_tasks_empty_when_no_session_open_for_project() {
        let data = StatusData {
            tasks: Some(TasksData {
                session: None,
                current: None,
                unreadable: false,
                sessions: Vec::new(),
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("tasks", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "");
    }

    #[test]
    fn renders_tasks_done_over_total_when_session_open() {
        let data = StatusData {
            tasks: Some(TasksData {
                session: Some(SessionProgress { done: 2, total: 5 }),
                current: None,
                unreadable: false,
                sessions: Vec::new(),
            }),
            ..Default::default()
        };
        let out = render_llmenv_widget("tasks", &data, None, &icons(), false, false).unwrap();
        assert_eq!(out, "\u{2611} 2/5");
    }

    #[test]
    fn render_tasks_honors_custom_format_with_current() {
        let data = StatusData {
            tasks: Some(TasksData {
                session: Some(SessionProgress { done: 2, total: 5 }),
                current: Some("Ship the release".to_string()),
                unreadable: false,
                sessions: Vec::new(),
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("{done}/{total} - {current}".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("tasks", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "2/5 - Ship the release");
    }

    #[test]
    fn render_tasks_current_defaults_to_empty_string_when_none() {
        let data = StatusData {
            tasks: Some(TasksData {
                session: Some(SessionProgress { done: 0, total: 0 }),
                current: None,
                unreadable: false,
                sessions: Vec::new(),
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("[{current}]".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("tasks", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "[]");
    }

    #[test]
    fn render_tasks_sanitizes_control_characters_in_current() {
        let data = StatusData {
            tasks: Some(TasksData {
                session: Some(SessionProgress { done: 0, total: 1 }),
                current: Some("evil\x1b[31mtitle".to_string()),
                unreadable: false,
                sessions: Vec::new(),
            }),
            ..Default::default()
        };
        let cfg = llmenv_config::WidgetConfig {
            format: Some("{current}".to_string()),
            ..Default::default()
        };
        let out = render_llmenv_widget("tasks", &data, Some(&cfg), &icons(), false, false).unwrap();
        assert_eq!(out, "evil[31mtitle");
    }

    #[test]
    fn missing_data_renders_empty() {
        let data = StatusData::default();
        for name in [
            "scopes",
            "plugins",
            "mcps",
            "icm",
            "cache",
            "config_stale",
            "throttle",
            "session_log",
            "tasks",
        ] {
            assert_eq!(
                render_llmenv_widget(name, &data, None, &icons(), false, false).unwrap(),
                "",
                "widget {name} should render empty on missing data"
            );
        }
    }

    #[test]
    fn unknown_widget_renders_none() {
        assert!(
            render_llmenv_widget(
                "not_real",
                &StatusData::default(),
                None,
                &icons(),
                false,
                false
            )
            .is_none()
        );
    }

    fn full_status_data() -> StatusData {
        StatusData {
            scopes: Some(ScopesData {
                tags: vec!["dev".into(), "rust".into()],
            }),
            plugins: Some(CountData {
                total: 12,
                errors: 1,
            }),
            context_mode: false,
            mcps: Some(CountData {
                total: 7,
                errors: 0,
            }),
            icm: Some(IcmData {
                memories: 142,
                concepts: Some(47),
            }),
            icm_failed: false,
            cache: Some(CacheData {
                prunable_bytes: Some(15_728_640),
                unreadable: 0,
            }),
            config_stale: Some(true),
            throttle: Some(ThrottleData {
                backend: "icm".to_string(),
                cooldown_secs: 45,
            }),
            throttle_error: None,
            throttle_conflict: None,
            session_log: Some(8),
            tasks: Some(TasksData {
                session: Some(SessionProgress { done: 2, total: 5 }),
                current: Some("Do the thing".to_string()),
                unreadable: false,
                sessions: Vec::new(),
            }),
            unreadable: false,
        }
    }

    /// (name, declared placeholders) for every llmenv widget that builds its
    /// output via a chained `format.replace()` call.
    const LLMENV_WIDGET_PLACEHOLDERS: &[(&str, &[&str])] = &[
        ("scopes", &["tags"]),
        ("plugins", &["total", "errors"]),
        ("mcps", &["total", "errors", "stale_icon"]),
        ("icm", &["memories", "concepts"]),
        ("cache", &["prunable", "prunable_raw"]),
        ("config_stale", &["stale_icon"]),
        (
            "throttle",
            &["raw", "cooldown_secs", "reason", "stale_icon"],
        ),
        ("session_log", &["icon", "entries"]),
        ("tasks", &["done", "total", "current"]),
    ];

    proptest! {
        /// The format string comes from user config — untrusted-ish. No
        /// arbitrary text should ever make a `.replace()` chain panic.
        #[test]
        fn llmenv_widget_never_panics_on_arbitrary_format_string(
            idx in 0..LLMENV_WIDGET_PLACEHOLDERS.len(),
            format in ".{0,200}",
        ) {
            let (name, _) = LLMENV_WIDGET_PLACEHOLDERS[idx];
            let cfg = llmenv_config::WidgetConfig {
                format: Some(format),
                ..Default::default()
            };
            let _ = render_llmenv_widget(name, &full_status_data(), Some(&cfg), &icons(), false, false);
        }

        /// Every placeholder a widget declares (present in its default format
        /// string) must be fully consumed by the `.replace()` chain — none
        /// should survive into the rendered output.
        #[test]
        fn llmenv_widget_consumes_all_declared_placeholders(junk in "[^{}]{0,10}") {
            let data = full_status_data();
            for (name, placeholders) in LLMENV_WIDGET_PLACEHOLDERS {
                let mut format = junk.clone();
                for p in *placeholders {
                    format.push('{');
                    format.push_str(p);
                    format.push('}');
                    format.push_str(&junk);
                }
                let cfg = llmenv_config::WidgetConfig {
                    format: Some(format),
                    ..Default::default()
                };
                let out =
                    render_llmenv_widget(name, &data, Some(&cfg), &icons(), false, false).unwrap();
                for p in *placeholders {
                    let token = format!("{{{p}}}");
                    prop_assert!(
                        !out.contains(&token),
                        "widget {name} left placeholder {token} unconsumed in {out:?}"
                    );
                }
            }
        }

    }
}
