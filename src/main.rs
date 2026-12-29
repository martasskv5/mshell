//! Commands for key bindings of niri. Each run does one thing and ends.

mod dropdown;
mod lock;
mod niri;
mod snap;
mod state;

use std::{
    io::{IsTerminal, stderr},
    process::{Command, ExitCode, exit},
};

use anyhow::{Result, bail};

const USAGE: &str = "\
Usage: mshell <command>

  snap <left|right|up|down>   Arrange the focused column: left and right give it half of the monitor,
                              and pressed again move it to the next one. Up and down maximize it, and
                              then move it to the monitor or workspace there.
  dropdown <terminal> [args]  Bring up a terminal of its own, or put it away if it has the focus
  lock                        Lock the screen, and return once it is locked
  lock status                 Succeed if it is locked
  --help, --version";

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
        ["--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        ["--version" | "-V"] => {
            println!("mshell {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => bail!("unknown command\n{USAGE}"),
    }
}
