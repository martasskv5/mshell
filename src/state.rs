//! What a command remembers for its next run, until the end of the session.

use std::{
    fs,
    path::{Path, PathBuf},
};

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
    replace(&path(name)?, &serde_json::to_vec(value)?)
}

/// Renamed, so that nobody ever sees half a file: neither niri nor another quick key press.
pub fn replace(path: &Path, content: &[u8]) -> Result<()> {
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".{}", std::process::id()));
    let new = PathBuf::from(new);
    fs::write(&new, content).with_context(|| new.display().to_string())?;
    fs::rename(&new, path).with_context(|| path.display().to_string())
}
