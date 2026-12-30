//! `llmenv statusline` — first-class statusline renderer. See
//! `docs/superpowers/specs/2026-07-15-statusline-design.md`.

pub(crate) mod data;
mod icons;
mod llmenv_widget;
mod peak;
mod task_scope;
mod template;
pub(crate) mod widget;

use crate::cli::style::{apply_style, truncate_ellipsis};
use std::io::Read;

pub use data::StatusData;
pub use icons::resolve_icons;
pub use llmenv_widget::render_llmenv_widget;
pub use template::{TemplateToken, parse_template};
pub use widget::render_engine_widget;

/// Shown where a widget value cannot be computed. A widget that fails on the time zone keeps its
/// configured format, puts this marker in place of the value, and logs a warning (#3071).
const UNKNOWN_MARKER: &str = "?";

/// The widget format (or `default`) with the marker in place of each named placeholder. A failed
/// widget keeps its layout this way (#3745).
fn fill_unknown(
    cfg: Option<&llmenv_config::WidgetConfig>,
    default: &str,
    placeholders: &[&str],
) -> String {
    let format = cfg.and_then(|c| c.format.as_deref()).unwrap_or(default);
    placeholders.iter().fold(format.to_owned(), |text, key| {
        text.replace(key, UNKNOWN_MARKER)
    })
}

const DEFAULT_ROW: &str = "{model} │ {folder} │ {branch} │ {context} │ {budget}";

/// The single row rendered when `config.yaml` can't be loaded or parsed
/// (#1052).
///
/// Without this the statusline just vanishes from every open terminal: the
/// command exits non-zero with empty stdout and the parse error goes to
/// stderr, which the engine discards. A blank statusline reads as "nothing to
/// show," not "your config is broken," so the user has no signal at all until
/// they happen to run another `llmenv` command.
///
/// Deliberately does *not* interpolate the underlying error. The statusline is
/// one short line of a shared prompt, and a serde YAML error is multi-line,
/// arbitrarily long, and derived from file contents — naming the remedy is
/// both more actionable and free of the truncation and control-character
/// concerns that embedding it would carry. `llmenv doctor` reports the real
/// error.
#[must_use]
pub fn render_config_error(use_color: bool) -> String {
    let row = crate::cli::style::apply_style(
        "\u{26a0}\u{fe0f} llmenv: config error \u{2014} run 'llmenv doctor'", // ⚠️ … —
        "bold red",
        use_color,
    );
    format!("{row}\n")
}

/// Strip C0 (`\x00`-`\x1F`, `\x7F`) and C1 (`\u{80}`-`\u{9F}`) control
/// characters from **untrusted free-text** (engine JSON fields, filesystem
/// paths/basenames, git branch names, PR URLs, tag/backend names). A stray
/// escape sequence (e.g. from a directory or branch name) would otherwise be
/// emitted verbatim into the user's terminal — an ANSI-injection vector.
///
/// This is applied by each widget at the point it interpolates untrusted data,
/// **not** by [`finish`], so that widgets can still emit their own *trusted*
/// escapes (OSC 8 hyperlinks, per-cell bar colors). Every widget that renders
/// external string data must route it through here.
fn sanitize(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

/// Wrap `text` in an OSC 8 terminal hyperlink to `url`. Callers must pass a
/// URL that already passed [`valid_url`] (scheme-checked, control-char-free) —
/// the OSC 8 payload is otherwise an escape-injection vector.
fn hyperlink(text: &str, url: &str) -> String {
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

/// Whether `url` is safe to embed in an OSC 8 hyperlink: `http`/`https` only,
/// and no control characters (which would break out of the escape sequence).
fn valid_url(url: &str) -> bool {
    (url.starts_with("http://") || url.starts_with("https://"))
        && !url.chars().any(char::is_control)
}

/// Apply per-widget truncation + style. Shared by every widget render path
/// (engine-sourced in `widget.rs`, llmenv-sourced in `llmenv_widget.rs`) —
/// hoisted here so the two modules don't each carry a byte-for-byte-identical
/// private copy.
///
/// `raw` must already have untrusted free-text sanitized by the widget (see
/// [`sanitize`]); `finish` deliberately does **not** strip control chars, so a
/// widget can emit trusted escapes (OSC 8 links, colored bars). `max_len`
/// truncation counts characters including any such escapes — set it only on
/// plain-text widgets.
fn finish(
    name: &str,
    raw: String,
    cfg: Option<&llmenv_config::WidgetConfig>,
    dyn_style: Option<&str>,
    use_color: bool,
) -> String {
    let truncated = match cfg.and_then(|c| c.max_len) {
        Some(max) => truncate_ellipsis(&raw, max),
        None => raw,
    };
    // Style precedence: an explicit per-widget `style` wins — including
    // `""`/`"none"`, which `apply_style` renders as plain, so it's the
    // per-widget colour opt-out. Else a widget-supplied dynamic style (e.g.
    // threshold coloring). Else the widget's static default colour.
    let style = cfg
        .and_then(|c| c.style.as_deref())
        .or(dyn_style)
        .unwrap_or_else(|| default_style(name));
    apply_style(&truncated, style, use_color)
}

/// Default ANSI style per widget, so a statusline with no per-widget `style:`
/// still renders with readable colour instead of monochrome. Opt out per
/// widget with `style: none` (or any unknown/empty style) or globally with
/// `statusline.style.color: false`. Unknown widget names get no colour.
fn default_style(name: &str) -> &'static str {
    match name {
        "model" => "bold cyan",
        "folder" => "blue",
        "branch" | "icm" => "magenta",
        "pr" => "bold magenta",
        "config_stale" | "usage_5h" | "usage_7d" => "yellow",
        "plugins" | "mcps" => "green",
        "peak" => "bold yellow",
        "throttle" => "bold red",
        // Subdued-but-legible widgets. A readable light gray (256-color)
        // rather than SGR-2 `dim`, which renders too faint to read on many
        // terminals.
        "budget" | "tokens" | "duration" | "cache_usage" | "cache" | "scopes" | "session_log" => {
            "color-248"
        }
        // `context` self-colors per cell (filled=threshold color, empty=dim)
        // — excluded here so `finish` doesn't wrap it in a second, static
        // color on top of its own threshold coloring.
        _ => "",
    }
}

/// Full render pipeline: stdin (engine JSON) + data file (llmenv stats) +
/// config (`statusline:` section) → ANSI rows, one `\n`-terminated line per
/// configured row. Never returns `Err` for "no data" conditions (missing data
/// file, malformed stdin) — only for a genuine I/O failure reading stdin
/// itself. See the design doc's "Renderer contract". An unrecognized widget
/// name in a row template renders `⚠️` (a typo, or a config still referencing
/// a widget that's since been renamed/removed) rather than vanishing
/// silently — unlike a *recognized* widget with nothing to show (e.g. `pr`
/// with no open PR), which still renders empty.
///
/// `live_extra_tags` must already be validated — the caller is expected to
/// have run it through `matcher::extra_tags_from_env` (or equivalently
/// `matcher::sanitize_tags`), the same charset/length/count checks every
/// other tag source in this crate goes through. This function does not
/// re-validate it; `render_scopes` only strips control characters before
/// display, not the tag charset.
///
/// # Errors
///
/// Returns an error if `stdin` cannot be read (not for malformed JSON on it,
/// which degrades to an empty [`EngineData`] instead).
pub fn run_statusline(
    config: &llmenv_config::Config,
    data_path: &std::path::Path,
    stdin: &mut impl Read,
    use_color: bool,
    live_extra_tags: &std::collections::BTreeSet<String>,
) -> anyhow::Result<String> {
    let mut stdin_buf = String::new();
    stdin.read_to_string(&mut stdin_buf)?;
    let engine_data = widget::parse_engine_data(&stdin_buf);
    let mut status_data = StatusData::load(data_path);
    if let Some(tasks) = status_data.tasks.as_mut() {
        task_scope::scope_tasks_to_caller(tasks, engine_data.session_id.as_deref());
    }
    // The snapshot file is only rewritten by `llmenv regenerate`, so its
    // `scopes` field goes stale the moment `$LLMENV_EXTRA_TAGS` changes
    // mid-session (#1538). Every other tag source (host/user/os/network/
    // project/content scopes) only changes on a `regenerate` anyway, so only
    // `$LLMENV_EXTRA_TAGS` needs to be re-read live here — unioned onto
    // whatever the snapshot already has, not a full scope re-evaluation
    // (which would add an unbounded content-scope directory walk and an
    // untimed network-scope subprocess fork to every render).
    let original_tags: std::collections::BTreeSet<String> = status_data
        .scopes
        .as_ref()
        .map(|s| s.tags.iter().cloned().collect())
        .unwrap_or_default();
    let mut tags = original_tags.clone();
    tags.extend(live_extra_tags.iter().cloned());
    status_data.scopes = Some(data::ScopesData {
        tags: tags.iter().cloned().collect(),
    });

    // #1547: `plugins`, `mcps`, and `throttle` are also tag-gated and only
    // recomputed at `regenerate` time, same root cause as #1538. `plugins`
    // resolves purely from top-level `config` (no merged-manifest input,
    // unlike `mcps`'s bundle-contributed servers or `throttle`'s merged
    // throttle list) — cheap enough to re-run against the live tag set on
    // every render instead of trusting a possibly-stale snapshot count.
    // A table of config.yaml wins, the root one first. With neither, a bundle can enable
    // context-mode, and the snapshot of the last render holds that answer.
    let context_mode = [
        config.features.as_ref(),
        config.capabilities.features.as_ref(),
    ]
    .into_iter()
    .flatten()
    .find_map(|f| f.context_mode.as_ref())
    .map_or(status_data.context_mode, |c| c.enabled);
    status_data.plugins = crate::materialize::collect_plugins(config, &tags, context_mode);

    // `mcps`/`throttle` can't cheaply live-refresh: their resolvers need the
    // merged manifest's bundle-contributed data, which isn't available from
    // `config` alone at render time without rebuilding it (the expensive
    // work `regenerate` does). A live tag not already in the snapshot means
    // the tag set active when they were last resolved may no longer match,
    // so flag them stale instead of silently showing a possibly-wrong count.
    // Only detects additions, same asymmetric limitation as the `scopes`
    // union above — a tag *removed* from `$LLMENV_EXTRA_TAGS` since the last
    // regenerate isn't detectable from the snapshot alone.
    let tags_drifted = live_extra_tags.iter().any(|t| !original_tags.contains(t));

    let cfg = config.statusline.clone().unwrap_or_default();
    // Global colour opt-out: `statusline.style.color: false` forces plain text
    // for every widget, layered on top of the runtime `--color`/TTY gate.
    let use_color = use_color && cfg.style.color;
    let rows: Vec<String> = if cfg.rows.is_empty() {
        vec![DEFAULT_ROW.to_string()]
    } else {
        cfg.rows.clone()
    };
    let icons = resolve_icons(cfg.style.icon_set, &cfg.icons);

    // Track per-widget timing when a trace sink is on.
    let mut widget_times: Option<std::collections::BTreeMap<String, u64>> =
        if crate::trace::enabled() {
            Some(std::collections::BTreeMap::new())
        } else {
            None
        };
    let t0 = std::time::Instant::now();

    let mut out = String::new();
    // A status file that exists but cannot be read is not "no data". Blank widgets would
    // look the same, so the marker goes on its own line before the rows (#2722).
    if status_data.unreadable {
        out.push_str(&crate::cli::style::apply_style(
            "status unreadable",
            "yellow",
            use_color,
        ));
        out.push('\n');
    }
    for row in &rows {
        let tokens = parse_template(row);
        let mut rendered_any = false;
        let mut line = String::new();
        for token in tokens {
            match token {
                TemplateToken::Literal(text) => line.push_str(&text),
                // `truncate` (the `{name:t}` shorthand) is deliberately
                // unused here: per the design doc it's "redundant with
                // max_len on the widget definition" — truncation already
                // applies whenever the widget's config sets `max_len`,
                // regardless of this flag.
                TemplateToken::Widget { name, truncate: _ } => {
                    let t_widget = std::time::Instant::now();
                    let widget_cfg = cfg.widgets.get(&name);
                    let resolved = render_engine_widget(&name, &engine_data, widget_cfg, use_color)
                        .or_else(|| {
                            render_llmenv_widget(
                                &name,
                                &status_data,
                                widget_cfg,
                                &icons,
                                use_color,
                                tags_drifted,
                            )
                        });
                    if let Some(times) = &mut widget_times {
                        let us = std::time::Duration::as_micros(&t_widget.elapsed()) as u64;
                        times.insert(name.to_string(), us);
                    }
                    // `None` from both renderers means `name` isn't a
                    // recognized widget at all (typo, or a renamed/removed
                    // widget still referenced from an old config) — visibly
                    // flag that instead of silently vanishing like a
                    // recognized-but-dataless widget legitimately does
                    // (`Some(String::new())`, e.g. `pr` with no open PR).
                    let value = resolved.unwrap_or_else(|| {
                        crate::cli::style::apply_style("\u{26a0}\u{fe0f}", "yellow", use_color)
                    }); // ⚠️
                    if !value.is_empty() {
                        rendered_any = true;
                    }
                    line.push_str(&value);
                }
            }
        }
        // No orphaned separators: a row whose only content is literal
        // separator text (all widgets empty) still needs *some* output per
        // the design doc, but must not display bare separators with no
        // data. Render an empty line for that row instead of the
        // separator-only text.
        if rendered_any {
            out.push_str(&line);
        }
        out.push('\n');
    }
    emit_statusline_trace(widget_times, t0);
    Ok(out)
}

/// Emit a `llmenv-trace {"op":"statusline", ...}` line with per-widget timing.
///
/// Called at the end of `run_statusline` when a trace sink is on.
fn emit_statusline_trace(
    widget_times: Option<std::collections::BTreeMap<String, u64>>,
    t0: std::time::Instant,
) {
    if let Some(times) = widget_times {
        let total_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
        let mut fields = serde_json::Map::new();
        fields.insert("total_us".to_string(), serde_json::json!(total_us));
        for (widget, us) in &times {
            fields.insert(format!("{widget}_us"), serde_json::json!(us));
        }
        crate::trace::emit_json_trace("statusline", fields);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use llmenv_config::StatuslineConfig;

    #[test]
    fn renders_default_single_row_when_config_absent() {
        let config = llmenv_config::Config::default();
        let stdin = br#"{"model": {"display_name": "Claude Opus 4.8"}}"#;
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json"); // missing file
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(out.contains("Opus"));
        assert!(out.contains(" │ "));
    }

    #[test]
    fn renders_configured_rows() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{model}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let stdin = br#"{"model": {"display_name": "GPT-Z"}}"#;
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(out.trim_end(), "GPT-Z");
    }

    #[test]
    fn missing_data_file_still_renders_engine_widgets() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{model} {plugins}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let stdin = br#"{"model": {"display_name": "GPT-Z"}}"#;
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("does-not-exist.json");
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(out.contains("GPT-Z"));
    }

    #[test]
    fn malformed_stdin_renders_engine_widgets_empty_not_error() {
        let config = llmenv_config::Config::default();
        let stdin = b"not json";
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        );
        assert!(out.is_ok(), "malformed stdin must degrade, not error");
    }

    #[test]
    fn all_widgets_empty_yields_empty_row() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{model}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let stdin = b"{}";
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(out, "\n");
    }

    #[test]
    fn renders_llmenv_widgets_from_real_data_file() {
        // `plugins` is live-recomputed from `config` on every render (#1547),
        // not read from the snapshot below — so `config` must declare a
        // collection that resolves to the same count the snapshot's stale
        // `plugins.total: 3` claims, gated on a tag already in the snapshot.
        let config = llmenv_config::Config {
            marketplace: vec![llmenv_config::Marketplace {
                name: "mk".into(),
                source: "https://example.com/mk".into(),
            }],
            plugin_collection: vec![llmenv_config::PluginCollection {
                name: "core".into(),
                when: vec!["rust".into()],
                plugins: vec!["mk:one".into(), "mk:two".into(), "mk:three".into()],
            }],
            statusline: Some(StatuslineConfig {
                rows: vec![
                    "{scopes} {plugins} {mcps} {icm} {cache} {config_stale} {throttle} {session_log}"
                        .to_string(),
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1",
                "v": 1,
                "ts": "2026-07-17T00:00:00Z",
                "scopes": { "tags": ["dev", "rust"] },
                "plugins": { "total": 3, "errors": 0 },
                "mcps": { "total": 2, "errors": 0 },
                "icm": { "memories": 10, "concepts": 4 },
                "cache": { "prunable_bytes": 2048 },
                "config_stale": true,
                "throttle": { "backend": "icm", "cooldown_secs": 12 },
                "session_log": 5
            })
            .to_string(),
        )
        .unwrap();

        let stdin = b"{}";
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();

        assert!(out.contains("dev · rust"), "scopes widget: {out}");
        assert!(out.contains("🔌 3"), "plugins widget: {out}");
        assert!(out.contains("MCP 2"), "mcps widget: {out}");
        assert!(out.contains("🧠 10"), "icm widget: {out}");
        assert!(out.contains("2 KB"), "cache widget: {out}");
        assert!(out.contains("icm: 12s"), "throttle widget: {out}");
        assert!(out.contains('5'), "session_log widget: {out}");
    }

    #[test]
    fn scopes_widget_unions_live_extra_tags_onto_stale_snapshot() {
        // Regression test for #1538: the snapshot file is only rewritten on
        // `llmenv regenerate`, so a tag added mid-session via
        // `$LLMENV_EXTRA_TAGS` must still show up in the statusline without
        // requiring a regenerate — unioned onto whatever the snapshot's last
        // regenerate already wrote (host/user/other scope tags), not a full
        // replacement of them.
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{scopes}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1",
                "v": 1,
                "ts": "2026-07-17T00:00:00Z",
                "scopes": { "tags": ["dev", "rust"] }
            })
            .to_string(),
        )
        .unwrap();

        // Simulates `$LLMENV_EXTRA_TAGS=python` being exported after the
        // snapshot above was written by the last `llmenv regenerate`.
        let live_extra_tags: std::collections::BTreeSet<String> =
            ["python".to_string()].into_iter().collect();
        let stdin = b"{}";
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &live_extra_tags,
        )
        .unwrap();

        assert!(out.contains("dev · python · rust"), "expected union: {out}");
    }

    #[test]
    fn plugins_widget_recomputes_live_when_tags_drift() {
        // Regression coverage for #1547: unlike mcps/throttle (which need the
        // merged manifest's bundle-contributed data, unavailable at render
        // time), `plugins` resolves entirely from top-level `config` — cheap
        // enough to re-run against the live tag set on every render instead
        // of trusting a possibly-stale snapshot count.
        let config = llmenv_config::Config {
            marketplace: vec![llmenv_config::Marketplace {
                name: "mk".into(),
                source: "https://example.com/mk".into(),
            }],
            plugin_collection: vec![llmenv_config::PluginCollection {
                name: "core".into(),
                when: vec!["python".into()],
                plugins: vec!["mk:one".into()],
            }],
            statusline: Some(StatuslineConfig {
                rows: vec!["{plugins}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1", "v": 1, "ts": "x",
                "scopes": { "tags": ["dev"] },
                "plugins": { "total": 0, "errors": 0 }
            })
            .to_string(),
        )
        .unwrap();

        // Simulates `$LLMENV_EXTRA_TAGS=python` being exported after the
        // snapshot above was written by the last `llmenv regenerate` — the
        // stored `plugins.total: 0` predates the collection becoming active.
        let live_extra_tags: std::collections::BTreeSet<String> =
            ["python".to_string()].into_iter().collect();
        let stdin = b"{}";
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &live_extra_tags,
        )
        .unwrap();

        assert!(
            out.contains("\u{1f50c} 1"), // 🔌 1
            "expected live-refreshed plugin count: {out}"
        );
    }

    #[test]
    fn the_live_plugin_count_keeps_context_mode_of_a_bundle() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{plugins}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1", "v": 1, "ts": "x",
                "scopes": { "tags": [] },
                "plugins": { "total": 1, "errors": 0 },
                "context_mode": true
            })
            .to_string(),
        )
        .unwrap();
        let out = run_statusline(
            &config,
            &data_path,
            &mut &b"{}"[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(
            out.contains("\u{1f50c} 1"),
            "the built-in plugin counts: {out}"
        );
    }

    #[test]
    fn a_context_mode_table_of_config_yaml_wins_over_the_snapshot() {
        let yaml = "statusline:\n  rows: ['{plugins}']\n\
                    capabilities:\n  features:\n    context_mode:\n      enabled: false\n";
        let config: llmenv_config::Config = serde_yaml::from_str(yaml).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1", "v": 1, "ts": "x",
                "scopes": { "tags": [] },
                "plugins": { "total": 1, "errors": 0 },
                "context_mode": true
            })
            .to_string(),
        )
        .unwrap();
        let out = run_statusline(
            &config,
            &data_path,
            &mut &b"{}"[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(
            out.contains("\u{1f50c} 0"),
            "the table turns the plugin off: {out}"
        );
    }

    #[test]
    fn mcps_widget_shows_stale_indicator_when_tags_drift() {
        // #1547: mcps can't cheaply live-refresh (its bundle-contributed
        // servers need the merged manifest, unavailable at render time), so
        // a tag-set drift since the last regenerate must surface as a
        // visible staleness marker instead of a silently wrong count.
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{mcps}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1", "v": 1, "ts": "x",
                "scopes": { "tags": ["dev"] },
                "mcps": { "total": 2, "errors": 0 }
            })
            .to_string(),
        )
        .unwrap();

        let live_extra_tags: std::collections::BTreeSet<String> =
            ["python".to_string()].into_iter().collect();
        let stdin = b"{}";
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &live_extra_tags,
        )
        .unwrap();

        assert!(out.contains("MCP 2"), "expected snapshot count kept: {out}");
        assert!(
            out.contains('~'), // default icon set glyph for config_stale
            "expected stale marker when tags drifted: {out}"
        );
    }

    #[test]
    fn mcps_widget_has_no_stale_indicator_when_tags_unchanged() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{mcps}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1", "v": 1, "ts": "x",
                "scopes": { "tags": ["dev"] },
                "mcps": { "total": 2, "errors": 0 }
            })
            .to_string(),
        )
        .unwrap();

        let stdin = b"{}";
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();

        assert_eq!(out.trim_end(), "MCP 2", "no stale marker without drift");
    }

    #[test]
    fn throttle_widget_shows_stale_indicator_when_tags_drift() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{throttle}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(
            &data_path,
            serde_json::json!({
                "$schema": "llmenv-status-v1", "v": 1, "ts": "x",
                "scopes": { "tags": ["dev"] },
                "throttle": { "backend": "icm", "cooldown_secs": 45 }
            })
            .to_string(),
        )
        .unwrap();

        let live_extra_tags: std::collections::BTreeSet<String> =
            ["python".to_string()].into_iter().collect();
        let stdin = b"{}";
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &live_extra_tags,
        )
        .unwrap();

        assert!(
            out.contains("icm: 45s"),
            "expected snapshot value kept: {out}"
        );
        assert!(
            out.contains('~'), // default icon set glyph for config_stale
            "expected stale marker when tags drifted: {out}"
        );
    }

    #[test]
    fn unknown_widget_name_in_template_renders_warning_glyph() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{bogus_widget}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = run_statusline(
            &config,
            std::path::Path::new("/nonexistent"),
            &mut &b""[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(out, "\u{26a0}\u{fe0f}\n"); // ⚠️
    }

    #[test]
    fn recognized_widget_with_no_data_still_renders_empty_not_warning() {
        // A recognized widget (e.g. `pr` with no open PR) legitimately
        // renders nothing — only a genuinely *unrecognized* name should
        // trigger the warning glyph.
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{pr}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = run_statusline(
            &config,
            std::path::Path::new("/nonexistent"),
            &mut &b""[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(out, "\n");
    }

    #[test]
    fn config_error_row_states_the_problem_and_the_remedy() {
        let out = render_config_error(false);
        assert!(out.contains("config error"), "{out:?}");
        assert!(out.contains("llmenv doctor"), "{out:?}");
        assert!(out.ends_with('\n'), "must terminate its row: {out:?}");
        assert_eq!(out.lines().count(), 1, "must stay one row: {out:?}");
        assert!(!out.contains('\u{1b}'), "no ANSI when color off: {out:?}");
    }

    #[test]
    fn config_error_row_is_colored_when_color_is_on() {
        let out = render_config_error(true);
        assert!(out.contains('\u{1b}'), "expected ANSI styling: {out:?}");
        assert!(out.contains("config error"), "{out:?}");
    }

    #[test]
    fn sanitize_removes_c0_and_c1_but_keeps_printable_and_newline_tab() {
        let input = "a\x1bb\u{9b}c\nd\te";
        assert_eq!(super::sanitize(input), "abc\nd\te");
    }

    #[test]
    fn finish_does_not_strip_control_chars_widgets_sanitize_their_own_data() {
        // finish no longer strips — it trusts the widget to have sanitized
        // untrusted data (so widgets can emit their own escapes). A widget's
        // own trusted content passes through unchanged.
        let out = finish("model", "Op\x1bus".to_string(), None, None, false);
        assert_eq!(out, "Op\x1bus");
    }

    #[test]
    fn finish_applies_default_color_when_no_style_configured() {
        // model's default style is "bold cyan" -> SGR codes 1;36.
        let out = finish("model", "Opus".to_string(), None, None, true);
        assert_eq!(out, "\x1b[1;36mOpus\x1b[0m");
    }

    #[test]
    fn finish_per_widget_style_none_opts_out_of_default_color() {
        let cfg = llmenv_config::WidgetConfig {
            style: Some("none".to_string()),
            ..Default::default()
        };
        let out = finish("model", "Opus".to_string(), Some(&cfg), None, true);
        assert_eq!(
            out, "Opus",
            "explicit style:none must suppress the default colour"
        );
    }

    #[test]
    fn global_color_off_forces_plain_even_with_color_flag() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{model}".to_string()],
                style: llmenv_config::StatuslineStyle {
                    color: false,
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        let stdin = br#"{"model":{"display_name":"Opus 4.8"}}"#;
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        // use_color=true at the call site, but style.color=false must win.
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            true,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(
            !out.contains('\u{1b}'),
            "global color off must emit no ANSI: {out:?}"
        );
    }

    #[test]
    fn an_unreadable_status_file_shows_a_marker_not_blank_widgets() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{branch}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        std::fs::write(&data_path, b"{not json").unwrap();
        let out = run_statusline(
            &config,
            &data_path,
            &mut &b"{}"[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(out.starts_with("status unreadable\n"), "{out:?}");
    }

    #[test]
    fn a_missing_status_file_shows_no_marker() {
        let config = llmenv_config::Config::default();
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        let out = run_statusline(
            &config,
            &data_path,
            &mut &b"{}"[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(!out.contains("status unreadable"), "{out:?}");
    }

    #[test]
    fn engine_sourced_control_chars_are_stripped_end_to_end() {
        let config = llmenv_config::Config {
            statusline: Some(StatuslineConfig {
                rows: vec!["{branch}".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        };
        // A branch name embedding a raw ANSI escape (git's own check-ref-format
        // would reject this in a real ref, but the widget must not trust that
        // upstream invariant — engine-sourced JSON is a separate trust boundary).
        let stdin = b"{\"branch\": {\"name\": \"feature\\u001b[31mBAD\"}}";
        let dir = tempfile::tempdir().unwrap();
        let data_path = dir.path().join("llmenv-status.json");
        let out = run_statusline(
            &config,
            &data_path,
            &mut &stdin[..],
            false,
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(
            !out.contains('\u{1b}'),
            "escape char leaked into output: {out:?}"
        );
        assert_eq!(out.trim_end(), "\u{1f33f} feature[31mBAD");
    }
}
