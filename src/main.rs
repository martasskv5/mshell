//! Commands for key bindings of niri. Each run does one thing and ends.

mod niri;
mod snap;
mod state;

use std::{
    io::{IsTerminal, stderr},
    process::{Command, ExitCode},
};

use anyhow::{Result, bail};

const USAGE: &str = "\
Usage: mshell <command>

  snap <left|right|up|down>   Arrange the focused column: left and right give it half of the monitor,
                              and pressed again move it to the next one. Up and down maximize it, and
                              then move it to the monitor or workspace there.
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
