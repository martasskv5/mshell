//! Commands for key bindings of niri, and for the packages and dotfiles behind it. Each run does one thing
//! and ends.

mod bootstrap;
mod check;
mod dotfiles;
mod dropdown;
mod keyboard;
mod kill;
mod lists;
mod lock;
mod niri;
mod packages;
mod process;
mod refresh;
mod snap;
mod source;
mod state;
mod toggle;
mod tools;

use std::{
    io::{IsTerminal, stderr},
    process::{Command, ExitCode, exit},
};

use anyhow::{Result, bail};

use crate::dotfiles::Dotfiles;

const USAGE: &str = "\
Usage: mshell <command>

  snap <left|right|up|down>   Arrange the focused column: left and right give it half of the monitor,
                              and pressed again move it to the next one. Up and down maximize it, and
                              then move it to the monitor or workspace there.
  dropdown <terminal> [args]  Bring up a terminal of its own, or put it away if it has the focus
  lock                        Lock the screen, and return once it is locked
  lock status                 Succeed if it is locked
  toggle <touchpad|game>      Switch the touchpad, or game mode: no animations, notifications or wallpaper, and
                              the performance profile
  kill                        End the program of the focused window
  refresh                     Restart Noctalia, and start kanshi and the wallpaper daemon if they are gone
  {keyboard}

  link                        Link the dotfiles to where the programs look for them
  collect [go]                Show which configuration is not in the dotfiles yet, or copy it there
  {check}
  {packages}

  {bootstrap}
  {serve}

  --help, --version";

fn usage() -> String {
    USAGE
        .replace("{keyboard}", keyboard::USAGE)
        .replace("{check}", check::USAGE)
        .replace("{packages}", packages::USAGE)
        .replace("{bootstrap}", bootstrap::USAGE)
        .replace("{serve}", source::USAGE.trim_start())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mshell: {error:#}");
            // Nobody sees the output of a key binding.
            if !stderr().is_terminal() {
                let text = format!("{error:#}");
                let shown = Command::new("notify-send")
                    .args(["-a", "mshell", "--", "mshell", &text])
                    .status();
                drop(shown);
            }
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<()> {
    match args {
        ["snap", direction] => snap::run(direction.parse()?),
        ["dropdown", command @ ..] => dropdown::run(command),
        ["lock"] => lock::run(),
        // Only the exit status, because it is asked every time the user is idle.
        ["lock", "status"] => exit(i32::from(!lock::is_locked()?)),
        ["toggle", what] => toggle::run(what),
        ["kill"] => kill::run(),
        ["refresh"] => refresh::run(),
        ["keyboard", args @ ..] => keyboard::run(args),
        ["link"] => Dotfiles::open()?.link(),
        ["collect"] => Dotfiles::open()?.collect(false),
        ["collect", "go"] => Dotfiles::open()?.collect(true),
        ["check", args @ ..] => check::run(args),
        [command @ ("install" | "update" | "remove"), args @ ..] => packages::run(command, args),
        ["packages", args @ ..] => packages::packages(args),
        ["bootstrap", args @ ..] => bootstrap::run(args),
        ["serve", args @ ..] => source::serve(args),
        ["init", args @ ..] => bootstrap::init(args),
        ["--help" | "-h"] => {
            println!("{}", usage());
            Ok(())
        }
        ["--version" | "-V"] => {
            println!("mshell {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => bail!("unknown command\n{}", usage()),
    }
}
