//! Locks the screen with mlock, or with hyprlock where mlock is missing or cannot lock.

use std::{
    fs::{self, File},
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};

use crate::state;

/// Returns once the screen is locked, because `swayidle -w` holds back the sleep until then.
pub fn run() -> Result<()> {
    // The idle timer and the key may come at the same time. The second one waits for the first.
    let turn = File::create(state::path("lock")?)?;
    turn.lock()?;

    // Even if a locker seems to run: that may be one of another session or a nested one, and only the
    // compositor knows. It refuses a second lock.
    let mlock = Command::new("mlock")
        .args(["--lock", "--daemonize"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status();
    match mlock {
        Ok(status) if status.success() => return Ok(()),
        _ if is_locked()? => return Ok(()),
        Ok(status) => eprintln!("mshell: mlock failed ({status}), trying hyprlock"),
        Err(error) => eprintln!("mshell: cannot start mlock ({error}), trying hyprlock"),
    }
    let mut hyprlock = Command::new("hyprlock")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Goes on when this program and its caller end.
        .process_group(0)
        .spawn()
        .context("the screen is NOT locked: neither mlock nor hyprlock works")?;
    // It does not tell when it is done.
    thread::sleep(Duration::from_secs(1));
    let ended = hyprlock.try_wait()?;
    ensure!(ended.is_none(), "the screen is NOT locked: hyprlock ended");
    Ok(())
}

/// Whether a lockscreen of this user runs.
pub fn is_locked() -> Result<bool> {
    let user = fs::metadata("/proc/self")?.uid();
    has_locker(Path::new("/proc"), user)
}

fn has_locker(proc: &Path, user: u32) -> Result<bool> {
    let processes = fs::read_dir(proc).with_context(|| proc.display().to_string())?;
    Ok(processes.flatten().any(|process| {
        // Any of them may end meanwhile.
        let read = |file| fs::read(process.path().join(file)).unwrap_or_default();
        let is_lock = match read("comm").trim_ascii_end() {
            b"hyprlock" => true,
            // Not its preview or greeter.
            b"mlock" => read("cmdline")
                .split(|b| *b == 0)
                .any(|arg| arg == b"--lock"),
            _ => false,
        };
        // Not the owner of the folder: that is root, because mlock protects its memory.
        is_lock && real_user(&read("status")) == Some(user)
    }))
}

fn real_user(status: &[u8]) -> Option<u32> {
    let status = str::from_utf8(status).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    line.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lockscreens_of_this_user_count() {
        let check = |comm: &str, cmdline: &str, user: u32| {
            let proc = tempfile::tempdir().unwrap();
            let process = proc.path().join("42");
            fs::create_dir(&process).unwrap();
            fs::write(process.join("comm"), format!("{comm}\n")).unwrap();
            fs::write(process.join("cmdline"), cmdline).unwrap();
            let status = format!("Name:\t{comm}\nUid:\t{user}\t0\t0\t0\n");
            fs::write(process.join("status"), status).unwrap();
            has_locker(proc.path(), 1000).unwrap()
        };
        assert!(check(
            "mlock",
            "/usr/bin/mlock\0--lock\0--daemonize\0",
            1000
        ));
        assert!(check("hyprlock", "hyprlock\0", 1000));
        assert!(!check("mlock", "mlock\0--lock\0", 1001));
        assert!(!check("mlock", "mlock\0--preview\0lock\0", 1000));
        assert!(!check("vim", "vim\0--lock\0", 1000));
    }
}
