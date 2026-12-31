//! The ICM transcript of each queue file. Only the sender writes this file, and one sender runs
//! at a time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context as _;

use crate::session_log::state;

const FILE: &str = "transcript-links.json";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Old links leave first. A dropped link only starts a new transcript.
const MAX_LINKS: usize = 2_000;

#[derive(Debug)]
pub(crate) struct Links {
    path: PathBuf,
    /// Queue file stem to transcript id and the second of the write.
    map: BTreeMap<String, (String, i64)>,
}

impl Links {
    /// # Errors
    /// The file exists but cannot be read. A new map would start a second transcript.
    pub(crate) fn load(state_dir: &Path) -> anyhow::Result<Self> {
        let path = state_dir.join(FILE);
        let bytes = llmenv_paths::read_file_bounded(&path, MAX_BYTES)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let map = match bytes {
            Some(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("cannot parse {}", path.display()))?,
            None => BTreeMap::new(),
        };
        Ok(Self { path, map })
    }

    /// The transcript of `stem`. A link that an older llmenv wrote for `session` counts, and its
    /// file is only read.
    pub(crate) fn get(&self, stem: &str, session: &str, old_links: &Path) -> Option<String> {
        if let Some((id, _)) = self.map.get(stem) {
            return (!id.is_empty()).then(|| id.clone());
        }
        state::linked_id_at(old_links, session).ok().flatten()
    }

    /// # Errors
    /// The file cannot be written.
    pub(crate) fn set(&mut self, stem: &str, id: &str, now: i64) -> anyhow::Result<()> {
        while !self.map.contains_key(stem) && self.map.len() >= MAX_LINKS {
            let oldest = self.map.iter().min_by_key(|(_, (_, at))| *at);
            let Some(oldest) = oldest.map(|(stem, _)| stem.clone()) else {
                break;
            };
            self.map.remove(&oldest);
        }
        self.map.insert(stem.to_string(), (id.to_string(), now));
        self.save()
    }

    /// ICM no longer holds the transcript. The empty entry also hides the link of an older
    /// llmenv, which still names it.
    ///
    /// # Errors
    /// The file cannot be written.
    pub(crate) fn forget(&mut self, stem: &str, now: i64) -> anyhow::Result<()> {
        self.set(stem, "", now)
    }

    /// # Errors
    /// The file cannot be written.
    pub(crate) fn save(&self) -> anyhow::Result<()> {
        let body = serde_json::to_vec(&self.map).context("cannot serialize the links")?;
        llmenv_paths::write_owner_only_atomic(&self.path, &body)
            .with_context(|| format!("cannot write {}", self.path.display()))
    }
}
