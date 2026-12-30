//! Installs, updates and removes packages, and keeps lists of what each device should have.

use std::{
    collections::BTreeSet,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    dotfiles::Dotfiles,
    lists::Lists,
    tools::{self, Tool},
};

/// For downloads that must not come from the cache of pacman. Beside it, so that its own user gets there.
const FRESH_CACHE: &str = "/var/cache/pacman/mshell-fresh";

pub const USAGE: &str = "\
  install [options] <package>...
                              Install from the repositories, or else the AUR, and add to the list of this device
                              uv:, pnpm:, cargo: and dotnet: before a name take it from there, as in uv:ruff
                              What is here and up to date stays as it is
  update [options]            Update the packages of the repositories and the AUR
  remove [options] <package>...
                              Remove, also from the list of this device
    -s, --shared              install, remove: change the list for all devices
    -k, --category <name>     install: put it there in the list; the start of the name is enough
    -f, --force               install: download and install again; update: download the databases again
    -t, --tools               update: also those from uv, pnpm, cargo and dotnet, to their latest versions
    -r, --recursive           remove: also what needs it, and what only it needed (-Rcs)
    -p, --pacman  -y, --yay   Use only this one
    -c, --confirm             Let it ask before it does anything
  packages                    Compare this device with its lists
  packages sync [--remove]    Install what is missing, and remove what is in no list";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Manager {
    Pacman,
    Yay,
}

#[derive(Debug, Default, PartialEq)]
struct Options<'a> {
    manager: Option<Manager>,
    confirm: bool,
    shared: bool,
    recursive: bool,
    force: bool,
    tools: bool,
    category: Option<&'a str>,
    packages: Vec<&'a str>,
}

impl<'a> Options<'a> {
    fn parse(command: &str, args: &[&'a str]) -> Result<Self> {
        let mut options = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match (*arg, command) {
                ("-p" | "--pacman", _) => options.manager = Some(Manager::Pacman),
                ("-y" | "--yay", _) => options.manager = Some(Manager::Yay),
                ("-c" | "--confirm", _) => options.confirm = true,
                ("-s" | "--shared", "install" | "remove") => options.shared = true,
                ("-r" | "--recursive", "remove") => options.recursive = true,
                ("-f" | "--force", "install" | "update") => options.force = true,
                ("-t" | "--tools", "update") => options.tools = true,
                ("-k" | "--category", "install") => {
                    options.category = Some(args.next().context("no category given")?);
                }
                (option, _) if option.starts_with('-') => {
                    bail!("unknown option `{option}` for {command}")
                }
                (package, "install" | "remove") => options.packages.push(package),
                (other, _) => bail!("{command} takes no `{other}`"),
            }
        }
        if command != "update" {
            ensure!(!options.packages.is_empty(), "no package given");
        }
        Ok(options)
    }
}

pub fn run(command: &str, args: &[&str]) -> Result<()> {
    if args.iter().any(|arg| matches!(*arg, "-h" | "--help")) {
        println!("{USAGE}");
        return Ok(());
    }
    let options = Options::parse(command, args)?;
    wait_for_children()?;
    match command {
        "install" => install(&options, lists()),
        "remove" => remove(&options, lists()),
        _ => update(&options),
    }
}

/// Without them the packages are still worth installing.
fn lists() -> Option<Lists> {
    match Dotfiles::open().and_then(|dotfiles| Lists::load(&dotfiles)) {
        Ok(lists) => Some(lists),
        Err(error) => {
            eprintln!("mshell: the package lists stay as they are: {error:#}");
            None
        }
    }
}

fn install(options: &Options, mut lists: Option<Lists>) -> Result<()> {
    // Before anything happens, because it can be misspelled.
    let category = match (&lists, options.category) {
        (Some(lists), Some(name)) => Some(lists.category(name)?),
        _ => None,
    };
    let mut record = |packages: &[&str]| {
        let names = installed_names(packages)?;
        mark_explicit(&names)?;
        if let Some(lists) = &mut lists {
            lists.add(&names, options.shared, category.as_deref());
            lists.save()?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let mut wanted = options.packages.clone();
    if (options.shared || category.is_some()) && !options.force {
        // Often it is here already, and only the list should change.
        let (there, missing): (Vec<_>, _) = wanted.into_iter().partition(|name| is_installed(name));
        record(&there)?;
        wanted = missing;
    }
    let (tools, wanted): (Vec<_>, Vec<_>) = wanted
        .into_iter()
        .partition(|name| Tool::parse(name).is_some());
    let (from_repos, from_aur) = match options.manager {
        Some(Manager::Pacman) => (wanted, vec![]),
        Some(Manager::Yay) => (vec![], wanted),
        None => wanted.into_iter().partition(|name| is_in_repos(name)),
    };
    for (manager, packages) in [(Manager::Pacman, from_repos), (Manager::Yay, from_aur)] {
        if packages.is_empty() {
            continue;
        }
        if options.force {
            install_fresh(manager, options.confirm, &packages)?;
        } else {
            manage(manager, &["-S", "--needed"], options.confirm, &packages)?;
        }
        record(&packages)?;
    }
    // Last, because their managers may be among the packages.
    for package in tools {
        if let Some((tool, name)) = Tool::parse(package) {
            let is_here = tool.has(name)?;
            if is_here && !options.force {
                println!("{package} is here already, `mshell update --tools` updates it");
            } else if is_here {
                tool.reinstall(name)?;
            } else {
                tool.install(name)?;
            }
            record(&[package])?;
        }
    }
    Ok(())
}

/// Without --needed pacman installs again, but from its cache. An empty one makes it download. The packages of
/// the AUR have theirs in the folder they are built in.
fn install_fresh(manager: Manager, confirm: bool, packages: &[&str]) -> Result<()> {
    keep_sudo()?;
    sudo(&["mkdir", "-p", FRESH_CACHE])?;
    let mut operation = vec!["-S", "--cachedir", FRESH_CACHE];
    if manager == Manager::Yay {
        operation.extend(["--redownload", "--rebuild", "--answerclean", "All"]);
    }
    let result = manage(manager, &operation, confirm, packages);
    sudo(&["rm", "-rf", FRESH_CACHE])?;
    result
}

/// What came as a dependency of something else would otherwise go when that goes.
fn mark_explicit(packages: &[String]) -> Result<()> {
    // It also fails when there are none.
    let (_, dependencies) = pacman(&["-Qqd"])?;
    let dependencies: BTreeSet<_> = dependencies.lines().collect();
    let packages = packages.iter().map(String::as_str);
    let marked: Vec<_> = packages.filter(|p| dependencies.contains(p)).collect();
    if marked.is_empty() {
        return Ok(());
    }
    keep_sudo()?;
    sudo(&[&["pacman", "-D", "--asexplicit", "--"], &marked[..]].concat())
}

fn update(options: &Options) -> Result<()> {
    let operation = if options.force { "-Syyu" } else { "-Syu" };
    if options.manager != Some(Manager::Yay) {
        manage(Manager::Pacman, &[operation], options.confirm, &[])?;
    }
    if options.manager != Some(Manager::Pacman) {
        // Once is enough for the databases.
        let is_first = options.manager == Some(Manager::Yay);
        let operation = if is_first { operation } else { "-Syu" };
        manage(Manager::Yay, &[operation], options.confirm, &[])?;
    }
    if options.tools {
        tools::update()?;
    }
    Ok(())
}

fn remove(options: &Options, mut lists: Option<Lists>) -> Result<()> {
    let (tools, packages): (Vec<_>, Vec<_>) = options
        .packages
        .iter()
        .partition(|name| Tool::parse(name).is_some());
    if !packages.is_empty() {
        let before = query(&["-Qq"])?;
        let manager = options.manager.unwrap_or(Manager::Pacman);
        let operation = if options.recursive { "-Rcs" } else { "-R" };
        manage(manager, &[operation], options.confirm, &packages)?;
        // Not only the named ones: others can go with them.
        let after = query(&["-Qq"])?;
        let gone = before.difference(&after).cloned().collect();
        unlist(options, &mut lists, gone)?;
    }
    for package in tools {
        if let Some((tool, name)) = Tool::parse(package) {
            tool.remove(name)?;
            unlist(options, &mut lists, [package.to_owned()].into())?;
        }
    }
    Ok(())
}

fn unlist(options: &Options, lists: &mut Option<Lists>, gone: BTreeSet<String>) -> Result<()> {
    let Some(lists) = lists else {
        return Ok(());
    };
    let is_named = |name: &String| options.packages.contains(&name.as_str());
    let (everywhere, here) = gone
        .into_iter()
        .partition(|name| options.shared && is_named(name));
    lists.remove_everywhere(&everywhere);
    lists.remove_here(&here);
    lists.save()
}

/// Compares, and with `sync` also acts. Always asks, because it can be much at once.
pub fn packages(args: &[&str]) -> Result<()> {
    let (sync, remove) = match args {
        [] => (false, false),
        ["sync"] => (true, false),
        ["sync", "--remove"] => (true, true),
        _ => bail!("unknown arguments\n{USAGE}"),
    };
    let lists = Lists::load(&Dotfiles::open()?)?;
    let wanted = lists.wanted();
    ensure!(!wanted.is_empty(), "the package lists are empty");
    let tools = tools::installed()?;
    let mut installed = query(&["-Qq"])?;
    installed.extend(tools.iter().cloned());
    let missing: Vec<_> = wanted.difference(&installed).map(String::as_str).collect();
    // Not what another package needs anyway.
    let mut explicit = query(&["-Qqet"])?;
    explicit.extend(tools);
    let unlisted: Vec<_> = explicit.difference(&wanted).map(String::as_str).collect();
    let show = |what: &str, packages: &[&str]| {
        println!("{what}: {}", packages.len());
        for package in packages {
            println!("  {package}");
        }
    };
    show("In the lists, but not installed", &missing);
    show("Installed, but in no list", &unlisted);
    if !sync {
        return Ok(());
    }
    wait_for_children()?;
    if !missing.is_empty() {
        let options = Options {
            confirm: true,
            packages: missing,
            ..Options::default()
        };
        install(&options, None)?;
    }
    if remove {
        let (tools, unlisted): (Vec<_>, Vec<_>) = unlisted
            .into_iter()
            .partition(|name| Tool::parse(name).is_some());
        if !unlisted.is_empty() {
            manage(Manager::Pacman, &["-Rs"], true, &unlisted)?;
        }
        // Their managers do not ask, so they stay for you to decide.
        if !tools.is_empty() {
            println!("To remove the others: mshell remove {}", tools.join(" "));
        }
    }
    Ok(())
}

/// With Ctrl+C the package manager ends in its own time, and this only after it.
fn wait_for_children() -> Result<()> {
    // Not ignored, because they would inherit that.
    signal_hook::flag::register(
        signal_hook::consts::SIGINT,
        Arc::new(AtomicBool::new(false)),
    )?;
    Ok(())
}

fn manage(manager: Manager, operation: &[&str], confirm: bool, packages: &[&str]) -> Result<()> {
    keep_sudo()?;
    let mut command = match manager {
        Manager::Pacman => {
            let mut command = Command::new("sudo");
            command.arg("pacman");
            command
        }
        Manager::Yay => Command::new("yay"),
    };
    command.args(operation);
    if !confirm {
        command.arg("--noconfirm");
    }
    if !packages.is_empty() {
        command.arg("--").args(packages);
    }
    let name = match manager {
        Manager::Pacman => "pacman",
        Manager::Yay => "yay",
    };
    println!("=== {name} {} {}", operation.join(" "), packages.join(" "));
    let status = command
        .status()
        .with_context(|| format!("cannot start {name}"))?;
    ensure!(status.success(), "{name} failed ({status})");
    Ok(())
}

fn sudo(args: &[&str]) -> Result<()> {
    let status = Command::new("sudo").args(args).status()?;
    ensure!(
        status.success(),
        "sudo {} failed ({status})",
        args.join(" ")
    );
    Ok(())
}

/// Asks for the password once, at the start. A download or a build can take longer than sudo remembers it, and
/// yay needs it only after that, and after pacman had its turn.
fn keep_sudo() -> Result<()> {
    static IS_KEPT: AtomicBool = AtomicBool::new(false);
    if IS_KEPT.swap(true, Ordering::Relaxed) {
        return Ok(());
    }
    let status = Command::new("sudo").arg("-v").status()?;
    ensure!(status.success(), "sudo refused");
    // Ends with this program.
    thread::spawn(|| {
        loop {
            thread::sleep(Duration::from_secs(50));
            let refreshed = Command::new("sudo")
                .args(["-n", "true"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if !refreshed.is_ok_and(|status| status.success()) {
                return;
            }
        }
    });
    Ok(())
}

fn pacman(args: &[&str]) -> Result<(bool, String)> {
    let output = Command::new("pacman")
        .args(args)
        .stderr(Stdio::null())
        .output()
        .context("cannot start pacman")?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok((output.status.success(), text))
}

fn query(args: &[&str]) -> Result<BTreeSet<String>> {
    let (worked, text) = pacman(args)?;
    ensure!(worked, "pacman {} failed", args.join(" "));
    Ok(text.lines().map(str::to_owned).collect())
}

fn is_in_repos(package: &str) -> bool {
    pacman(&["-Si", "--", package]).is_ok_and(|(worked, _)| worked)
}

fn is_installed(package: &str) -> bool {
    if let Some((tool, name)) = Tool::parse(package) {
        return tool.has(name).unwrap_or(false);
    }
    pacman(&["-Qq", "--", without_repo(package)]).is_ok_and(|(worked, _)| worked)
}

/// `extra/niri` is allowed too.
fn without_repo(package: &str) -> &str {
    package.rsplit_once('/').map_or(package, |(_, name)| name)
}

/// The packages behind those names, which can also be groups or what a package provides.
fn installed_names(names: &[&str]) -> Result<Vec<String>> {
    let mut packages = Vec::new();
    for name in names {
        if let Some((tool, tool_name)) = Tool::parse(name) {
            if tool.has(tool_name)? {
                packages.push((*name).to_owned());
            } else {
                eprintln!("mshell: `{name}` is not installed under this name, so it is in no list");
            }
            continue;
        }
        let name = without_repo(name);
        let (mut worked, mut text) = pacman(&["-Qq", "--", name])?;
        if !worked {
            (worked, text) = pacman(&["-Qqg", "--", name])?;
        }
        if !worked {
            eprintln!("mshell: `{name}` is not installed under this name, so it is in no list");
            continue;
        }
        packages.extend(text.lines().map(str::to_owned));
    }
    Ok(packages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_belong_to_their_command() {
        let options = Options::parse("install", &["-y", "a", "--shared", "b"]).unwrap();
        assert_eq!(options.manager, Some(Manager::Yay));
        assert_eq!(options.packages, ["a", "b"]);
        assert!(options.shared && !options.confirm);
        assert!(Options::parse("install", &["-r", "a"]).is_err());
        assert!(Options::parse("remove", &["-r", "a"]).unwrap().recursive);
        assert!(Options::parse("remove", &["-s"]).is_err());
        assert!(Options::parse("update", &[]).is_ok());
        assert!(Options::parse("update", &["a"]).is_err());
        let options = Options::parse("install", &["-k", "cli", "a"]).unwrap();
        assert_eq!(
            (options.category, options.packages),
            (Some("cli"), vec!["a"])
        );
        assert!(Options::parse("install", &["a", "-k"]).is_err());
        assert!(Options::parse("install", &["a", "-t"]).is_err());
    }
}
