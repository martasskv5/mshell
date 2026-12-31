//! Looks for a newer mshell, and for changes of the dotfiles that matter on this device. It only looks.

use std::{
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};

use crate::dotfiles::Dotfiles;

pub const USAGE: &str = "\
check [--notify]            Look for a newer mshell, and for new changes of the dotfiles for this device. With
                              --notify as a notification, and only if there are any";

const LATEST: &str = "https://github.com/martasskv5/mshell/releases/latest";
/// Right after the login the network may not be there yet.
const TRIES: u32 = 10;
const PAUSE: Duration = Duration::from_secs(30);
/// More do not fit into a notification.
const SHOWN: usize = 5;
/// Not that of a remote, so that nothing else changes for the user.
const FETCHED: &str = "refs/mshell/upstream";

pub fn run(args: &[&str]) -> Result<()> {
    match args {
        [] => print(),
        ["--notify"] => notify(),
        _ => bail!("usage: mshell {USAGE}"),
    }
}

fn print() -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let release = newer_release();
    match &release {
        Ok(Some(new)) => {
            println!("mshell {new} is out, this is {current}. install.sh updates it:\n  {LATEST}");
        }
        Ok(None) => println!("mshell {current} is up to date"),
        Err(error) => eprintln!("mshell: {error:#}"),
    }
    let files = changed_files();
    match &files {
        Ok(files) if files.is_empty() => println!("dotfiles: nothing new for this device"),
        Ok(files) => println!(
            "dotfiles: {} to pull\n  {}",
            count(files.len()),
            files.join("\n  ")
        ),
        Err(error) => eprintln!("dotfiles: {error:#}"),
    }
    ensure!(
        release.is_ok() && files.is_ok(),
        "could not check everything"
    );
    Ok(())
}

/// Says nothing about what it could not check: without a network that would be at every login.
fn notify() -> Result<()> {
    let mut release = newer_release();
    for _ in 1..TRIES {
        if release.is_ok() {
            break;
        }
        thread::sleep(PAUSE);
        release = newer_release();
    }
    if let Ok(Some(new)) = release {
        let text = format!("This is {}", env!("CARGO_PKG_VERSION"));
        show(&format!("mshell {new} is out"), &text)?;
    }
    if let Ok(files) = changed_files()
        && !files.is_empty()
    {
        let title = format!("Dotfiles: {} to pull", count(files.len()));
        show(&title, &shorten(&files))?;
    }
    Ok(())
}

fn show(title: &str, text: &str) -> Result<()> {
    // The text can have markup, the title cannot.
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let status = Command::new("notify-send")
        .args(["-a", "mshell", "--", title, &text])
        .status()
        .context("cannot start notify-send")?;
    ensure!(status.success(), "notify-send failed");
    Ok(())
}

fn count(files: usize) -> String {
    match files {
        1 => "1 changed file".to_owned(),
        _ => format!("{files} changed files"),
    }
}

fn shorten(files: &[String]) -> String {
    let mut text = files[..files.len().min(SHOWN)].join("\n");
    if files.len() > SHOWN {
        text += &format!("\nand {} more", files.len() - SHOWN);
    }
    text
}

/// The version of the latest release, if it is newer than this one.
fn newer_release() -> Result<Option<String>> {
    // GitHub redirects to the page of the release, and that ends with its tag.
    let output = Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--max-time", "20"])
        .args(["-o", "/dev/null", "-w", "%{url_effective}", LATEST])
        .stderr(Stdio::null())
        .output()
        .context("cannot start curl")?;
    ensure!(output.status.success(), "cannot reach {LATEST}");
    let address = String::from_utf8(output.stdout)?;
    let tag = address.rsplit('/').next().unwrap_or_default();
    let latest = tag.strip_prefix('v').unwrap_or(tag);
    let number = version(latest).with_context(|| format!("no version in {address}"))?;
    let is_newer = Some(number) > version(env!("CARGO_PKG_VERSION"));
    Ok(is_newer.then(|| latest.to_owned()))
}

fn version(text: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<_>> = text.split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
}

/// Those that others changed since the last common commit, and that this device uses.
fn changed_files() -> Result<Vec<String>> {
    let dotfiles = Dotfiles::open()?;
    fetch(&dotfiles)?;
    let host = &dotfiles.host;
    let range = format!("HEAD...{FETCHED}");
    let text = git(&dotfiles)
        // Without renames, or a file that moves to another device would not show up.
        .args(["diff", "--name-only", "--no-renames", "-z", &range, "--"])
        .args(["shared", "home", "mshell.json", "packages/shared.txt"])
        .args([format!("hosts/{host}"), format!("packages/{host}.txt")])
        .output()?;
    ensure!(
        text.status.success(),
        "cannot compare: {}",
        String::from_utf8_lossy(&text.stderr).trim()
    );
    let text = String::from_utf8_lossy(&text.stdout);
    let files = text.split('\0').filter(|file| !file.is_empty());
    Ok(files.map(str::to_owned).collect())
}

/// Never asks for a password or the passphrase of a key.
fn fetch(dotfiles: &Dotfiles) -> Result<()> {
    let ask = |args: &[&str]| -> Option<String> {
        let output = git(dotfiles).args(args).output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        (output.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
    };
    // What `git pull` would take.
    let branch = ask(&["symbolic-ref", "--short", "HEAD"]);
    let upstream = branch.and_then(|branch| {
        let remote = ask(&["config", &format!("branch.{branch}.remote")])?;
        Some((remote, ask(&["config", &format!("branch.{branch}.merge")])?))
    });
    let (remote, branch) = upstream.unwrap_or_else(|| ("origin".to_owned(), "HEAD".to_owned()));
    let address = ask(&["remote", "get-url", &remote])
        .with_context(|| format!("{} has no remote {remote}", dotfiles.root.display()))?;

    // A public repository needs no key over https.
    for address in over_https(&address).iter().chain([&address]) {
        let status = Command::new("timeout")
            .args(["60", "git", "-C"])
            .arg(&dotfiles.root)
            .args(["-c", "credential.helper=", "-c", "core.askPass="])
            .args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head"])
            .args(["--", address, &format!("+{branch}:{FETCHED}")])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("cannot start git")?;
        if status.success() {
            return Ok(());
        }
    }
    bail!("cannot fetch {address}: no network, or it is private and there is no key in the agent");
}

fn git(dotfiles: &Dotfiles) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(&dotfiles.root);
    command
}

/// Nothing if it is not an address for ssh.
fn over_https(address: &str) -> Option<String> {
    let (host, path) = match address.strip_prefix("ssh://") {
        Some(rest) => rest.split_once('/')?,
        None if address.contains("://") => return None,
        None => address.split_once(':')?,
    };
    // A colon after a slash belongs to a local path.
    if host.contains('/') {
        return None;
    }
    let host = host.rsplit('@').next()?;
    // The port is that of ssh.
    let host = host.split(':').next()?;
    Some(format!("https://{host}/{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_becomes_https() {
        let https = Some("https://github.com/me/dots.git".to_owned());
        for address in [
            "git@github.com:me/dots.git",
            "github.com:me/dots.git",
            "ssh://git@github.com/me/dots.git",
            "ssh://git@github.com:22/me/dots.git",
        ] {
            assert_eq!(over_https(address), https);
        }
        for address in ["https://github.com/me/dots.git", "/srv/dots", "./a:b"] {
            assert_eq!(over_https(address), None);
        }
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(version("0.10.0") > version("0.9.1"));
        assert_eq!(version("latest"), None);
        assert_eq!(version("1.0"), None);
    }

    #[test]
    fn a_notification_stays_short() {
        let files: Vec<_> = (1..=7).map(|n| n.to_string()).collect();
        assert_eq!(shorten(&files[..5]), "1\n2\n3\n4\n5");
        assert_eq!(shorten(&files), "1\n2\n3\n4\n5\nand 2 more");
    }
}
