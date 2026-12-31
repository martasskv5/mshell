//! Restarts what draws the desktop, for when it did not come up after the login, or hangs.

use std::{
    fs::{self, File, TryLockError},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use niri_ipc::Action;

use crate::{
    niri::Niri,
    process::{self, Process},
    state, toggle,
};

const SHELL: &str = "noctalia";
/// It closes in less than a second, unless it hangs.
const END: Duration = Duration::from_secs(3);
const SIGN: Duration = Duration::from_secs(2);
/// Right after the login it can take some seconds.
const START: Duration = Duration::from_secs(15);

pub fn run() -> Result<()> {
    // Another key press while it starts would end it again.
    let turn = File::create(state::path("refresh")?)?;
    match turn.try_lock() {
        Err(TryLockError::WouldBlock) => return Ok(()),
        other => other?,
    }

    let mut niri = Niri::connect()?;
    // By niri, so that they outlive this program and get the environment of the session.
    let mut start = |command: &[&str]| {
        let command = command.iter().map(|&arg| arg.to_owned()).collect();
        niri.act(Action::Spawn { command })
    };
    // While the screen is locked niri starts nothing, and does not say so. Noctalia would end and not come back.
    let sign = state::path("refresh-sign")?;
    drop(fs::remove_file(&sign));
    start(&["touch", &sign.to_string_lossy()])?;
    ensure!(
        wait(SIGN, || Ok(sign.exists()))?,
        "niri starts no programs now; is the screen locked?"
    );
    fs::remove_file(sign)?;
    // These work or are gone, so they are not restarted: the monitors and the wallpaper would flicker.
    if !runs("kanshi")? {
        start(&["kanshi"])?;
    }
    // Game mode ends it on purpose.
    if !runs(toggle::WALLPAPER_DAEMON)? && !toggle::is_game()? {
        start(&[toggle::WALLPAPER_DAEMON, "--format", "xrgb"])?;
    }
    // It does not start while another one still runs.
    end(SHELL)?;
    start(&[SHELL])?;
    if !wait(START, || Ok(answers()))? {
        bail!("Noctalia does not start, see ~/.cache/noctalia/noctalia.log");
    }
    // It forgets this.
    if toggle::is_game()? {
        toggle::silence();
    }
    Ok(())
}

fn running(name: &str) -> Result<impl Iterator<Item = Process>> {
    Ok(process::of_session()?.filter(move |process| process.name() == name))
}

fn runs(name: &str) -> Result<bool> {
    Ok(running(name)?.next().is_some())
}

fn end(name: &str) -> Result<()> {
    let processes: Vec<_> = running(name)?.collect();
    // Looking for them again would not do: they lose their environment a moment before their files, among them
    // the lock that keeps the next one from starting.
    let ended = || Ok(processes.iter().all(Process::has_ended));
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        for process in processes.iter().filter(|process| !process.has_ended()) {
            process.signal(signal);
        }
        if wait(END, ended)? {
            return Ok(());
        }
    }
    bail!("cannot end {name}");
}

fn answers() -> bool {
    // With a limit, because it may accept the question and then hang.
    let status = Command::new("timeout")
        .args(["2", SHELL, "msg", "status"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.is_ok_and(|status| status.success())
}

/// Whether it became true in that time.
fn wait(limit: Duration, is_done: impl Fn() -> Result<bool>) -> Result<bool> {
    let start = Instant::now();
    loop {
        if is_done()? {
            return Ok(true);
        }
        if start.elapsed() > limit {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(50));
    }
}
