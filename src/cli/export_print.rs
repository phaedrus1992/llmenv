//! The `export` lines that `llmenv export` prints.

use anyhow::Context as _;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::env_vars::{validate_var_name, validate_var_value};
use super::{firing_bundles, marker_disabled_bundle_names};
use crate::config::{Bundle, Config};
use crate::scope::ActiveScopes;
use crate::scope::matcher::Env;

/// The `export` lines for `vars`. Every variable is validated before any line is returned, so one
/// bad value fails the whole export and a shell never sources part of it (#543). With
/// `bundle_list`, each line first names its source, so an explained export shows which bundles
/// fired.
pub(super) fn export_lines(
    vars: &BTreeMap<String, String>,
    bundle_list: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut lines = Vec::with_capacity(vars.len() * 2);
    for (key, value) in vars {
        validate_var_name(key).with_context(|| format!("variable '{key}'"))?;
        validate_var_value(value).with_context(|| format!("variable '{key}': invalid value"))?;
        if let Some(bundle_list) = bundle_list {
            if key.starts_with("LLMENV_") {
                lines.push("# source: llmenv introspection".to_string());
            } else {
                lines.push(format!("# source: adapter (bundles: {bundle_list})"));
            }
        }
        lines.push(format!(
            "export {}={}",
            key,
            llmenv_util::shell::single_quote(value)
        ));
    }
    Ok(lines)
}

/// Print the `export` lines for `vars`. Nothing prints unless every variable is valid.
pub(super) fn print_exports(
    vars: &BTreeMap<String, String>,
    bundle_list: Option<&str>,
) -> anyhow::Result<()> {
    for line in export_lines(vars, bundle_list)? {
        println!("{line}");
    }
    Ok(())
}

/// The bundles that fire, and the scopes that the materialize step uses. With `--scope`, only that
/// scope's tags and `enable_bundles` count, because `--scope` narrows the export. A bundle that any
/// active scope disables stays off, because narrowing never turns a bundle on (#3269). An unknown
/// scope id fires nothing, and a warning says so (#1399): `launch` injects the result into an
/// agent, so a typo must not hand it every active scope.
pub(super) fn select_firing<'a>(
    config: &'a Config,
    active: &ActiveScopes,
    env: &Env,
    scope: Option<&str>,
    tag: Option<&str>,
) -> (Vec<&'a Bundle>, ActiveScopes) {
    let Some(scope_id) = scope else {
        let firing = firing_bundles(&config.bundle, active, tag);
        return (firing, active.clone());
    };
    // The narrowed scopes carry every active disable, so the firing set and the cache shape,
    // which both read `disable_bundles`, agree.
    let mut all_disabled: Vec<String> = marker_disabled_bundle_names(active).into_iter().collect();
    all_disabled.sort();
    let filtered_scopes = active
        .scopes
        .iter()
        .filter(|s| s.id == scope_id)
        .map(|s| {
            let mut s = s.clone();
            s.disable_bundles = all_disabled.clone();
            s
        })
        .collect::<Vec<_>>();
    if filtered_scopes.is_empty() {
        eprintln!(
            "warning: scope '{scope_id}' not active in current environment \
             — no bundles will fire for this scope"
        );
        // Fully empty, including `extra_tags`, so "nothing fired" is the one shape of a miss.
        let empty = ActiveScopes::default();
        let firing = firing_bundles(&config.bundle, &empty, tag);
        return (firing, empty);
    }
    let mut filtered_tags: BTreeSet<String> = filtered_scopes
        .iter()
        .flat_map(|s| s.tags.iter().cloned())
        .collect();
    if !env.os.is_empty() {
        filtered_tags.insert(env.os.clone());
    }
    filtered_tags.extend(active.extra_tags.iter().cloned());
    let filtered = ActiveScopes {
        scopes: filtered_scopes,
        tags: filtered_tags,
        extra_tags: active.extra_tags.clone(),
        ..Default::default()
    };
    let firing = firing_bundles(&config.bundle, &filtered, tag);
    (firing, filtered)
}

/// Adds `LLMENV_TMPDIR`, one temp folder for every engine (#4260), and returns that folder.
///
/// # Errors
/// The state folder cannot be found.
pub(super) fn add_shared_tmp(vars: &mut BTreeMap<String, String>) -> anyhow::Result<PathBuf> {
    let shared_tmp = crate::adapter::temp_dir::shared_dir()?;
    crate::adapter::temp_dir::record_root(vars);
    // A folder problem must not cost the shell every other variable.
    let value = match crate::adapter::temp_dir::create(&shared_tmp) {
        Ok(dir) => dir,
        Err(e) => {
            crate::agent_notice::record_logged(format!(
                "llmenv: LLMENV_TMPDIR is empty, because its folder is not usable ({e:#}). \
                 Fix: check the owner and the mode of the state folder. Then run \
                 `unset LLMENV_TMPDIR`, and the shell hook exports again at the next prompt."
            ));
            // Empty, not absent: the shell hook would else export again on every prompt.
            String::new()
        }
    };
    vars.insert(crate::adapter::temp_dir::SHARED_VAR.to_owned(), value);
    Ok(shared_tmp)
}

/// Prints `unset` for the temp values that an earlier llmenv exported (#4260). A shell of an engine
/// has them on purpose, so it keeps them.
pub(super) fn print_stale_unsets(
    vars: &BTreeMap<String, String>,
    shared_tmp: &Path,
    cache_dir_root: &Path,
) {
    let in_engine = [
        crate::adapter::temp_dir::ENGINE_MARKER,
        "CLAUDECODE",
        "OPENCODE_TERMINAL",
    ]
    .iter()
    .any(|marker| std::env::var_os(marker).is_some());
    if in_engine {
        return;
    }
    let stale = crate::adapter::temp_dir::stale_shell_vars(
        |name| std::env::var_os(name),
        shared_tmp,
        cache_dir_root,
    );
    // With no project scope, a value of an earlier project would make the shell hook export on
    // each prompt (#4685).
    let left_project = ["LLMENV_ACTIVE_PROJECT", "LLMENV_PROJECT_ROOT"]
        .into_iter()
        .filter(|name| std::env::var_os(name).is_some());
    for name in stale
        .into_iter()
        .chain(left_project)
        .filter(|name| !vars.contains_key(*name))
    {
        println!("unset {name}");
    }
}

#[cfg(test)]
mod tests;
