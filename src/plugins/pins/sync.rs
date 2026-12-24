//! `plugin-sync` for the pinned plugins: find the commit of each pin, fetch it, and write the
//! record.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use semver::Version;

use super::git::{PinGit, SystemPinGit};
use super::{PinRecord, RECORD_FORMAT, clone_path, record_path, tags};
use crate::config::Pin;
use crate::plugins::cache;

/// The pin work of one `plugin-sync`. It lists the tags of a marketplace one time.
pub(crate) struct PinSync<'a> {
    cache_root: &'a Path,
    git: &'a dyn PinGit,
    listed: HashMap<String, String>,
}

/// The commit that a pin names, with the tag of a version pin.
struct Target {
    commit: String,
    tag: Option<Version>,
}

impl<'a> PinSync<'a> {
    pub(crate) fn new(cache_root: &'a Path) -> Self {
        Self::with_git(cache_root, &SystemPinGit)
    }

    pub(super) fn with_git(cache_root: &'a Path, git: &'a dyn PinGit) -> Self {
        Self {
            cache_root,
            git,
            listed: HashMap::new(),
        }
    }

    /// Fails when the live manifest of a marketplace takes no pin, so the sync does not report
    /// success for a pin that every render would drop.
    ///
    /// # Errors
    /// The manifest cannot be read, or it sets `metadata.pluginRoot`.
    pub(crate) fn check_live(live: &Path) -> Result<()> {
        if let Some((_, manifest)) = cache::read_manifest(live)?
            && manifest.pointer("/metadata/pluginRoot").is_some()
        {
            anyhow::bail!(
                "llmenv cannot pin a plugin of a marketplace that sets metadata.pluginRoot. \
                 Fix: remove the pin"
            );
        }
        Ok(())
    }

    /// The tag form of a pin that holds `old`, when the marketplace has a release for it.
    pub(crate) fn pin_for(
        &mut self,
        marketplace: &str,
        source: &str,
        plugin: &str,
        old: &Version,
    ) -> Option<String> {
        // A major of 0 puts breaking changes in the minor number, so only the full version holds.
        let pin = match old.major {
            0 => Pin::Exact(old.clone()),
            major => Pin::Major(major),
        };
        let url = cache::split_source_ref(source).0;
        self.target(marketplace, url, plugin, &pin)
            .ok()
            .map(|_| pin.to_string())
    }

    /// Syncs one pin and writes its record. The record of an earlier sync stays on an error.
    ///
    /// # Errors
    /// The source is unsafe, no release matches, the fetch fails, or the marketplace at that
    /// commit does not hold the plugin in a folder of its own.
    pub(crate) fn sync(
        &mut self,
        marketplace: &str,
        source: &str,
        plugin: &str,
        pin: &Pin,
    ) -> Result<PinRecord> {
        cache::reject_unsafe_source(source)?;
        let url = cache::split_source_ref(source).0;
        let record_file = record_path(self.cache_root, marketplace, plugin, pin)
            .with_context(|| format!("'{plugin}@{marketplace}' is not a valid name"))?;
        let target = self.target(marketplace, url, plugin, pin)?;
        let clone = self.clone_at(marketplace, url, &target.commit)?;
        let (plugin_dir, root) = plugin_folder(&clone, plugin)?;
        let version = crate::plugins::versions::plugin_version(&root);
        if let (Some(tag), Some(version)) = (&target.tag, &version)
            && tag != version
        {
            eprintln!(
                "warning: {plugin}@{marketplace}: the tag says {tag} and plugin.json says {version}"
            );
        }
        let record = PinRecord {
            format: RECORD_FORMAT,
            commit: target.commit,
            tag: target.tag.map(|v| format!("{plugin}--v{v}")),
            version: version.map(|v| v.to_string()),
            plugin_dir,
            looked_up_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        };
        let text = serde_json::to_string_pretty(&record)?;
        llmenv_paths::write_owner_only_atomic(&record_file, text.as_bytes())
            .with_context(|| format!("cannot write {}", record_file.display()))?;
        Ok(record)
    }

    fn target(&mut self, marketplace: &str, url: &str, plugin: &str, pin: &Pin) -> Result<Target> {
        if let Pin::Commit(commit) = pin {
            return Ok(Target {
                commit: commit.clone(),
                tag: None,
            });
        }
        if !self.listed.contains_key(marketplace) {
            let listed = self.git.tags(url)?;
            self.listed.insert(marketplace.to_owned(), listed);
        }
        let listed = self.listed.get(marketplace).map_or("", String::as_str);
        let releases = tags::releases(listed, plugin);
        let version = match pin {
            Pin::Major(major) => tags::newest_of_major(&releases, *major),
            Pin::Exact(version) => Some(version),
            // A commit pin returned above.
            Pin::Commit(_) => None,
        };
        let found = version
            .and_then(|v| releases.get_key_value(v))
            .map(|(v, commit)| (v.clone(), commit.clone()));
        let Some((version, commit)) = found else {
            anyhow::bail!(
                "no tag {plugin}--v<version> matches '{pin}'. The newest versions are: {}. Fix: \
                 change the pin, or pin a commit id",
                tags::newest_five(&releases)
            );
        };
        Ok(Target {
            commit,
            tag: Some(version),
        })
    }

    /// The clone at `commit`, fetched into a staging folder first, so a failed fetch leaves no
    /// half clone at the final path.
    fn clone_at(&self, marketplace: &str, url: &str, commit: &str) -> Result<PathBuf> {
        let dest = clone_path(self.cache_root, marketplace, commit)
            .with_context(|| format!("'{commit}' is not a commit id"))?;
        if dest.is_dir() {
            return Ok(dest);
        }
        let parent = dest.parent().context("a clone path has no parent")?;
        crate::paths::create_dir_owner_only(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
        let staging = parent.join(format!(".staging-{}-{commit}", std::process::id()));
        if staging.exists() {
            std::fs::remove_dir_all(&staging)
                .with_context(|| format!("removing {}", staging.display()))?;
        }
        self.git.fetch(url, commit, &staging)?;
        match std::fs::rename(&staging, &dest) {
            Ok(()) => Ok(dest),
            // Another sync put the same commit there.
            Err(_) if dest.is_dir() => Ok(dest),
            Err(e) => Err(e).with_context(|| format!("renaming into {}", dest.display())),
        }
    }
}

/// The folder of `plugin` in the marketplace clone, relative to it and in full.
fn plugin_folder(clone: &Path, plugin: &str) -> Result<(String, PathBuf)> {
    let (path, manifest) = cache::read_manifest(clone)?
        .context("the marketplace has no .claude-plugin/marketplace.json at that commit")?;
    if manifest.pointer("/metadata/pluginRoot").is_some() {
        anyhow::bail!("llmenv cannot pin a plugin of a marketplace that sets metadata.pluginRoot");
    }
    let entry = cache::manifest_plugins(&path, &manifest)?
        .into_iter()
        .find(|e| e.name == plugin)
        .with_context(|| format!("the marketplace at that commit does not list '{plugin}'"))?;
    let source = entry.source.as_str();
    if !(source == "." || source.starts_with("./")) {
        anyhow::bail!(
            "'{plugin}' comes from another repository or a package, so its marketplace entry \
             holds the version. Fix: remove the pin"
        );
    }
    let relative = match source.trim_start_matches("./").trim_end_matches('/') {
        "" | "." => String::new(),
        _ => cache::clean_subdir(plugin, source)?,
    };
    let base = std::fs::canonicalize(clone)
        .with_context(|| format!("cannot resolve {}", clone.display()))?;
    let root = std::fs::canonicalize(base.join(&relative))
        .with_context(|| format!("the folder '{source}' is not in the marketplace"))?;
    if !root.starts_with(&base) {
        anyhow::bail!("the folder '{source}' leaves the marketplace");
    }
    Ok((relative, root))
}
