//! Finds running programs.

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

pub struct Process(PathBuf);

impl Process {
    /// Empty if it ended meanwhile.
    fn read(&self, file: &str) -> Vec<u8> {
        fs::read(self.0.join(file)).unwrap_or_default()
    }

    /// Linux cuts it off after 15 bytes.
    pub fn name(&self) -> String {
        String::from_utf8_lossy(self.read("comm").trim_ascii_end()).into_owned()
    }

    pub fn command_line(&self) -> Vec<String> {
        let line = self.read("cmdline");
        let line = String::from_utf8_lossy(&line);
        let line = line.strip_suffix('\0').unwrap_or(&line);
        line.split('\0').map(str::to_owned).collect()
    }

    /// Does nothing if it ended meanwhile.
    pub fn signal(&self, signal: i32) {
        let id = self
            .0
            .file_name()
            .and_then(|name| name.to_str()?.parse().ok());
        if let Some(id) = id.filter(|id| *id > 1) {
            // SAFETY: takes only numbers.
            unsafe { libc::kill(id, signal) };
        }
    }

    /// Not a zombie either: other threads of one can still have files open.
    pub fn has_ended(&self) -> bool {
        !self.0.exists()
    }

    fn has_variable(&self, variable: &str) -> bool {
        let environment = self.read("environ");
        environment
            .split(|byte| *byte == 0)
            .any(|entry| entry == variable.as_bytes())
    }

    /// Not the owner of the folder: that is root for programs that protect their memory, like mlock.
    fn user(&self) -> Option<u32> {
        let status = String::from_utf8(self.read("status")).ok()?;
        let line = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
        line.split_whitespace().next()?.parse().ok()
    }
}

pub fn by_id(id: i32) -> Process {
    Process(Path::new("/proc").join(id.to_string()))
}

/// Those of this user.
pub fn own() -> Result<impl Iterator<Item = Process>> {
    of(Path::new("/proc"), fs::metadata("/proc/self")?.uid())
}

/// Those that this niri started, and not another one of the same user, like a nested one.
pub fn of_session() -> Result<impl Iterator<Item = Process>> {
    let socket = std::env::var("NIRI_SOCKET").context("NIRI_SOCKET is not set")?;
    let variable = format!("NIRI_SOCKET={socket}");
    Ok(own()?.filter(move |process| process.has_variable(&variable)))
}

pub fn of(proc: &Path, user: u32) -> Result<impl Iterator<Item = Process>> {
    let entries = fs::read_dir(proc).with_context(|| proc.display().to_string())?;
    Ok(entries
        .flatten()
        .map(|entry| Process(entry.path()))
        .filter(move |process| process.user() == Some(user)))
}

/// Of the program with that name, if this user runs it.
pub fn command_line(name: &str) -> Result<Option<Vec<String>>> {
    let found = own()?.find(|process| process.name() == name);
    Ok(found.map(|process| process.command_line()))
}
