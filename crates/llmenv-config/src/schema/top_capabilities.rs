use super::{Capabilities, CodebaseMemory, Config, Features, Memory};

impl Config {
    /// The capabilities that config.yaml gives to the merge: `capabilities:`, plus the hosts of
    /// the top-level `host:` table, so that a bundle can name one of them (#4746).
    #[must_use]
    pub fn top_capabilities(&self) -> Capabilities {
        let mut top = self.capabilities.clone();
        top.host.extend(self.host.clone());
        top
    }

    /// The `memory` entries of config.yaml, from `features:` and `capabilities.features:`.
    #[must_use]
    pub fn own_memory(&self) -> Vec<Memory> {
        self.own_entries(|f| &f.memory)
    }

    /// The `codebase_memory` entries of config.yaml, from both tables.
    #[must_use]
    pub fn own_codebase_memory(&self) -> Vec<CodebaseMemory> {
        self.own_entries(|f| &f.codebase_memory)
    }

    fn own_entries<T: Clone + PartialEq>(&self, list: fn(&Features) -> &Vec<T>) -> Vec<T> {
        let tables = [self.features.as_ref(), self.capabilities.features.as_ref()];
        let mut entries: Vec<T> = tables
            .into_iter()
            .flatten()
            .flat_map(|f| list(f).clone())
            .collect();
        llmenv_util::dedup(&mut entries);
        entries
    }
}
