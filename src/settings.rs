use std::{fs, path::PathBuf};

use crate::{
    model::{Res, Settings},
    store::write_file,
};

pub struct SettingsFile {
    file: PathBuf,
    pub current: Settings,
}

impl SettingsFile {
    /// Reads the settings. A missing or damaged file gives the defaults.
    pub fn open(file: PathBuf) -> Self {
        let stored = fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok());
        Self { file, current: stored.unwrap_or_default() }
    }

    pub fn update(&mut self, change: impl FnOnce(&mut Settings)) -> Res<()> {
        let before = self.current.clone();
        change(&mut self.current);
        if self.current == before {
            return Ok(());
        }
        let text = serde_json::to_string_pretty(&self.current).map_err(|e| e.to_string())?;
        write_file(&self.file, &text)
    }
}
