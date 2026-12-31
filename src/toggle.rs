//! Switches things off and on that niri has no command for.
//!
//! niri reads its configuration again when it changes. So this rewrites a small file that `config.kdl`
//! includes last. It holds everything that is switched, because it is always written as a whole.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};
use niri_ipc::Action;
use serde::{Deserialize, Serialize};

use crate::{niri::Niri, process, state};

/// Stays after a logout, as the included file does.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Switched {
    touchpad_off: bool,
    /// Only during game mode.
    before_game: Option<Before>,
}

/// What game mode has to bring back. Nothing where it could not be found out.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Before {
    do_not_disturb: Option<String>,
    power_profile: Option<String>,
    /// The command line of the wallpaper daemon, if it was running.
    wallpaper: Option<Vec<String>>,
}

pub const WALLPAPER_DAEMON: &str = "awww-daemon";

pub fn run(what: &str) -> Result<()> {
    let mut switched = load()?;
    let mut niri = Niri::connect()?;
    match what {
        "touchpad" => {
            switched.touchpad_off = !switched.touchpad_off;
            apply(&mut niri, &switched)?;
            notify("Touchpad", !switched.touchpad_off);
        }
        "game" => {
            if let Some(before) = switched.before_game.take() {
                apply(&mut niri, &switched)?;
                end_game(&mut niri, &before)?;
                notify("Game mode", false);
            } else {
                let before = Before {
                    do_not_disturb: ask("noctalia", &["msg", "notification-dnd-status"]),
                    power_profile: ask("powerprofilesctl", &["get"]),
                    wallpaper: process::command_line(WALLPAPER_DAEMON)?,
                };
                switched.before_game = Some(before);
                apply(&mut niri, &switched)?;
                // Before it turns off the notifications.
                notify("Game mode", true);
                start_game(switched.before_game.as_ref().unwrap_or(&Before::default()));
            }
        }
        _ => bail!("cannot toggle `{what}`, only touchpad and game"),
    }
    Ok(())
}

pub fn is_game() -> Result<bool> {
    Ok(load()?.before_game.is_some())
}

fn load() -> Result<Switched> {
    let json = dir()?.join("toggle.json");
    match fs::read(&json) {
        Ok(text) => serde_json::from_slice(&text).with_context(|| json.display().to_string()),
        Err(_) => Ok(Switched::default()),
    }
}

/// Not `$XDG_STATE_HOME`, because the path in `config.kdl` cannot follow it.
pub fn dir() -> Result<PathBuf> {
    let home = std::env::home_dir().context("no home folder")?;
    let dir = home.join(".local/state/mshell");
    fs::create_dir_all(&dir).with_context(|| dir.display().to_string())?;
    Ok(dir)
}

fn apply(niri: &mut Niri, switched: &Switched) -> Result<()> {
    let dir = dir()?;
    state::replace(&dir.join("toggle.json"), &serde_json::to_vec(switched)?)?;
    state::replace(&dir.join("toggle.kdl"), config(switched).as_bytes())?;
    // It would notice by itself, but only after a moment.
    niri.act(Action::LoadConfigFile { path: None })
}

fn config(switched: &Switched) -> String {
    let mut text = "// Written by `mshell toggle`.\n".to_owned();
    if switched.touchpad_off {
        text += "input { touchpad { off; }; }\n";
    }
    if switched.before_game.is_some() {
        text += "animations { off; }\n";
    }
    text
}

/// What fails here is only reported: the rest of game mode is still worth having.
fn start_game(before: &Before) {
    if before.do_not_disturb.is_some() {
        silence();
    }
    if before.power_profile.is_some() {
        attempt("powerprofilesctl", &["set", "performance"]);
    }
    if before.wallpaper.is_some() {
        attempt("awww", &["kill"]);
    }
}

pub fn silence() {
    attempt("noctalia", &["msg", "notification-dnd-set", "on"]);
}

fn end_game(niri: &mut Niri, before: &Before) -> Result<()> {
    if let Some(state) = &before.do_not_disturb {
        attempt("noctalia", &["msg", "notification-dnd-set", state]);
    }
    if let Some(profile) = &before.power_profile {
        attempt("powerprofilesctl", &["set", profile]);
    }
    // It may run again already, after a new login.
    if let Some(command) = &before.wallpaper
        && process::command_line(WALLPAPER_DAEMON)?.is_none()
    {
        // Shows the last wallpaper by itself.
        let command = command.clone();
        niri.act(Action::Spawn { command })?;
    }
    Ok(())
}

fn ask(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn attempt(program: &str, args: &[&str]) {
    let run = || -> Result<()> {
        let status = Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .status()?;
        ensure!(status.success(), "{status}");
        Ok(())
    };
    if let Err(error) = run() {
        eprintln!("mshell: {program} {}: {error:#}", args.join(" "));
    }
}

fn notify(what: &str, is_on: bool) {
    let state = if is_on { "on" } else { "off" };
    let hint = "string:x-canonical-private-synchronous:mshell-toggle";
    attempt(
        "notify-send",
        &["-a", "mshell", "-e", "-u", "low", "-h", hint, what, state],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_can_be_on() {
        let mut switched = Switched::default();
        assert_eq!(config(&switched).lines().count(), 1);
        switched.touchpad_off = true;
        assert!(config(&switched).contains("touchpad { off; }"));
        assert!(!config(&switched).contains("animations"));
        switched.before_game = Some(Before::default());
        assert!(config(&switched).contains("touchpad { off; }"));
        assert!(config(&switched).contains("animations { off; }"));
    }
}
