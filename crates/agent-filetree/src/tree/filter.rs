//! Which names a tree leaves out of its rows.

use std::ffi::OsStr;

/// The entries a tree leaves out of its rows, by name at any depth.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameFilter {
    /// Whether names that start with a dot are hidden.
    pub hides_dotfiles: bool,
    /// The exact names hidden.
    pub hidden_names: Vec<String>,
}

impl NameFilter {
    pub(super) fn hides(&self, name: &OsStr) -> bool {
        (self.hides_dotfiles && name.as_encoded_bytes().starts_with(b"."))
            || self
                .hidden_names
                .iter()
                .any(|hidden| name == hidden.as_str())
    }
}
