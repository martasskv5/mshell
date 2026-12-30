//! Ends the program of the focused window, for when it no longer closes by itself.

use std::process::Command;

use anyhow::{Result, ensure};

use crate::{niri::Niri, process};

pub fn run() -> Result<()> {
    let Some(window) = Niri::connect()?.focused_window()? else {
        return Ok(());
    };
    let Some(pid) = window.pid.filter(|pid| *pid > 1) else {
        anyhow::bail!("niri does not know the process of this window");
    };
    // It holds the windows of all X11 programs, and niri knows only this one.
    ensure!(
        !process::by_id(pid).name().starts_with("xwayland-sat"),
        "this is an X11 window; ending its process would close all of them"
    );
    let status = Command::new("kill").arg(pid.to_string()).status()?;
    ensure!(status.success(), "cannot end process {pid}");
    Ok(())
}
