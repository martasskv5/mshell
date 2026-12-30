//! The repository with the configuration: `shared` is for all devices, `hosts/<name>` for one.

use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::SystemTime,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

pub struct Dotfiles {
    pub root: PathBuf,
    pub host: String,
}

/// `mshell.json` in the repository.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// What `collect` finds here is shared; on other devices it belongs to the device.
    pub main_host: Option<String>,
    /// Names that `collect` leaves alone. `*` stands for anything.
    pub collect_skip: Vec<String>,
    /// Names with files in `shared` and in `hosts`, so that no copy can be right.
    pub merge_by_hand: Vec<String>,
    /// For `bootstrap`: repositories to clone, by the place below the home folder.
    pub clone: BTreeMap<String, String>,
    /// For `bootstrap`: units to enable, if they are there.
    pub services: Vec<String>,
    pub user_services: Vec<String>,
}

pub fn home() -> Result<PathBuf> {
    std::env::home_dir().context("no home folder")
}

impl Dotfiles {
    /// `$MSHELL_DOTFILES`, or else `~/dotfiles`.
    pub fn place() -> Result<PathBuf> {
        Ok(match std::env::var_os("MSHELL_DOTFILES") {
            Some(root) => std::path::absolute(root)?,
            None => home()?.join("dotfiles"),
        })
    }

    /// Makes the folder of this device, and returns whether it is new.
    pub fn prepare(root: &Path) -> Result<bool> {
        let host = root.join("hosts").join(Self::host()?);
        if host.is_dir() {
            return Ok(false);
        }
        fs::create_dir_all(host.join("apps"))?;
        // git does not keep empty folders.
        fs::write(host.join("apps/.gitkeep"), "")?;
        println!("new: {}", host.display());
        Ok(true)
    }

    fn host() -> Result<String> {
        let host = fs::read_to_string("/etc/hostname").context("/etc/hostname")?;
        let host = host.trim().to_owned();
        ensure!(!host.is_empty(), "/etc/hostname is empty");
        Ok(host)
    }

    pub fn open() -> Result<Self> {
        let root = Self::place()?;
        ensure!(root.is_dir(), "no dotfiles in {}", root.display());
        Ok(Self {
            root,
            host: Self::host()?,
        })
    }

    pub fn settings(&self) -> Result<Settings> {
        let path = self.root.join("mshell.json");
        match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).with_context(|| path.display().to_string()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => Err(error).with_context(|| path.display().to_string()),
        }
    }

    /// Puts links to the configuration where the programs look for it.
    pub fn link(&self) -> Result<()> {
        let shared = self.root.join("shared");
        let host = self.root.join("hosts").join(&self.host);
        ensure!(host.is_dir(), "missing {}", host.display());
        let home = home()?;
        let config = home.join(".config");
        // For files that programs generate, or include and miss.
        for name in ["niri", "kitty", "noctalia", "rofi"] {
            fs::create_dir_all(host.join(name))?;
        }
        fs::create_dir_all(&config)?;

        // By place, so that those of the device win.
        let mut links = BTreeMap::new();
        for source in [visible(&shared)?, visible(&host.join("apps"))?].concat() {
            let name = file_name(&source);
            if name != "systemd" {
                links.insert(config.join(name), source);
            }
        }
        links.insert(config.join("host"), host.clone());

        // The units one by one, because systemd adds its own next to them.
        let systemd = config.join("systemd");
        if systemd.is_symlink() {
            fs::remove_file(&systemd)?;
        }
        let units = systemd.join("user");
        fs::create_dir_all(&units)?;
        for folder in [&shared, &host] {
            for source in visible(&folder.join("systemd/user"))? {
                let name = file_name(&source);
                if !name.ends_with(".wants") {
                    links.insert(units.join(name), source);
                }
            }
        }

        let settings = host.join("noctalia-gui.toml");
        if settings.is_file() {
            let noctalia = home.join(".local/state/noctalia");
            fs::create_dir_all(&noctalia)?;
            links.insert(noctalia.join("settings.toml"), settings);
        }
        for source in entries(&self.root.join("home"))? {
            let name = file_name(&source);
            if name.starts_with('.') && name != ".gitkeep" {
                links.insert(home.join(name), source);
            }
        }

        let mut changed = 0;
        for (place, source) in &links {
            changed += usize::from(link(source, place)?);
        }

        // Not there in a container, for example.
        let reload = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .stderr(Stdio::null())
            .status();
        drop(reload);
        // Updates the previews of the mlock themes.
        if self.root.join("scripts/git-hooks").is_dir() {
            let status = Command::new("git")
                .arg("-C")
                .arg(&self.root)
                .args(["config", "core.hooksPath", "scripts/git-hooks"])
                .status()
                .context("cannot start git")?;
            ensure!(status.success(), "cannot set the git hooks");
        }
        println!(
            "linked for {}: {changed} of {} changed",
            self.host,
            links.len()
        );
        Ok(())
    }

    /// The files of the shells, for new dotfiles.
    pub fn collect_home(&self) -> Result<()> {
        for name in [
            ".bashrc",
            ".bash_profile",
            ".profile",
            ".zshrc",
            ".zprofile",
            ".zshenv",
        ] {
            let source = home()?.join(name);
            if source.is_file() && !source.is_symlink() {
                println!("COPY {name} -> home/{name}");
                fs::copy(source, self.root.join("home").join(name))?;
            }
        }
        Ok(())
    }

    /// Copies the configuration that is not in the repository yet, or only tells which.
    pub fn collect(&self, copy: bool) -> Result<()> {
        let settings = self.settings()?;
        let is_main = settings.main_host.as_ref() == Some(&self.host);
        for source in visible(&home()?.join(".config"))? {
            let name = file_name(&source);
            if source.is_symlink() {
                continue;
            }
            let is_skipped = |pattern: &String| matches(pattern, &name);
            if name == "host" || settings.collect_skip.iter().any(is_skipped) {
                println!("SKIP {name}");
                continue;
            }
            let size = megabytes(&source)?;
            if size > 5 {
                println!("BIG  {name} ({size} MB)");
                continue;
            }
            let shared = Path::new("shared").join(&name);
            let to = if is_main {
                shared
            } else {
                let shared = self.root.join(shared);
                if shared.exists() && is_same(&source, &shared)? {
                    continue;
                }
                if settings.merge_by_hand.contains(&name) {
                    println!("MERGE BY HAND {name}");
                    continue;
                }
                Path::new("hosts").join(&self.host).join("apps").join(&name)
            };
            let place = self.root.join(&to);
            if place.exists() {
                continue;
            }
            println!("COPY {name} -> {}", to.display());
            if copy {
                fs::create_dir_all(place.parent().context("no folder")?)?;
                let status = Command::new("cp")
                    .arg("-a")
                    .args([&source, &place])
                    .status()?;
                ensure!(status.success(), "cannot copy {name}");
            }
        }
        Ok(())
    }
}

/// Returns whether anything changed. What is in the way gets another name.
fn link(source: &Path, place: &Path) -> Result<bool> {
    if fs::read_link(place).is_ok_and(|target| target == source) {
        return Ok(false);
    }
    if place.is_symlink() {
        fs::remove_file(place)?;
    } else if place.exists() {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?;
        let mut backup = place.as_os_str().to_owned();
        backup.push(format!(".bak.{}", now.as_secs()));
        let backup = PathBuf::from(backup);
        if backup.symlink_metadata().is_ok() {
            bail!("{} exists already", backup.display());
        }
        fs::rename(place, &backup).with_context(|| place.display().to_string())?;
        println!("kept {}", backup.display());
    }
    symlink(source, place).with_context(|| place.display().to_string())?;
    println!("{} -> {}", place.display(), source.display());
    Ok(true)
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Sorted, without broken links. Nothing if there is no such folder.
fn entries(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error).with_context(|| folder.display().to_string()),
    };
    let mut paths = Vec::new();
    for entry in entries {
        paths.push(entry?.path());
    }
    paths.retain(|path| path.exists());
    paths.sort();
    Ok(paths)
}

fn visible(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = entries(folder)?;
    paths.retain(|path| !file_name(path).starts_with('.'));
    Ok(paths)
}

/// Rounded up, as `du` does.
fn megabytes(path: &Path) -> Result<u64> {
    let output = Command::new("du")
        .arg("-sm")
        .arg(path)
        .stderr(Stdio::null())
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let size = text.split_whitespace().next().and_then(|n| n.parse().ok());
    size.with_context(|| format!("no size of {}", path.display()))
}

fn is_same(one: &Path, other: &Path) -> Result<bool> {
    let status = Command::new("diff")
        .arg("-rq")
        .args([one, other])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    Ok(status.success())
}

/// `*` stands for anything, everything else for itself.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((start, rest)) => name.strip_prefix(start).is_some_and(|name| {
            let mut ends = name.char_indices().map(|(at, _)| at).chain([name.len()]);
            ends.any(|at| matches(rest, &name[at..]))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_star_stands_for_anything() {
        assert!(matches("zen", "zen"));
        assert!(!matches("zen", "zenity"));
        assert!(matches("keepass*", "keepassxc"));
        assert!(matches("keepass*", "keepass"));
        assert!(matches("*chrom*", "google-chrome"));
        assert!(matches("*.bak.*", "kitty.bak.1798036331"));
        assert!(!matches("*.bak.*", "kitty"));
        assert!(matches("*š", "šš"));
    }
}
