//! What a command remembers for its next run, until the end of the session.

use std::{fs, path::PathBuf};

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};

/// In a folder that exists.
pub fn path(name: &str) -> Result<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    let dir = PathBuf::from(runtime).join("mshell");
    fs::create_dir_all(&dir).with_context(|| dir.display().to_string())?;
    Ok(dir.join(name))
}

/// Nothing if there is none, or if another version wrote it.
pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&fs::read(path(name).ok()?).ok()?).ok()
}

pub fn save<T: Serialize>(name: &str, value: &T) -> Result<()> {
    let path = path(name)?;
    // Renamed, so that two quick key presses never see half a file.
    let new = path.with_extension(std::process::id().to_string());
    fs::write(&new, serde_json::to_vec(value)?).with_context(|| new.display().to_string())?;
    fs::rename(&new, &path).with_context(|| path.display().to_string())
}
