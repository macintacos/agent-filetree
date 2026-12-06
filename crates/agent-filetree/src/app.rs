use std::path::{Path, PathBuf};

pub struct App {
    root: PathBuf,
}

impl App {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}
