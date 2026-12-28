use super::{Capabilities, Config};

impl Config {
    /// The capabilities that config.yaml gives to the merge: `capabilities:`, plus the hosts of
    /// the top-level `host:` table, so that a bundle can name one of them (#4746).
    #[must_use]
    pub fn top_capabilities(&self) -> Capabilities {
        let mut top = self.capabilities.clone();
        top.host.extend(self.host.clone());
        top
    }
}
