//! Installs, updates and removes packages, and keeps lists of what each device should have.

use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::Path,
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

/// Where pacman looks for the hooks of the administrator.
const HOOKS: &str = "/etc/pacman.d/hooks";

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
        "install" => {
            install(&options, lists())?;
            // Read again, because installing changed them.
            lists().map_or(Ok(()), |lists| set_capabilities(&lists))
        }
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
        None if wanted.is_empty() => (vec![], vec![]),
        None => {
            // Asking for each one takes pacman a quarter of a second. Only groups and such are not in there.
            let all = query(&["-Slq"]).unwrap_or_default();
            wanted
                .into_iter()
                .partition(|name| all.contains(*name) || is_in_repos(name))
        }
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

/// For a new device: everything in its lists, whatever of it works. Returns what did not.
pub fn install_listed(lists: &Lists) -> Result<Vec<String>> {
    let mut installed = query(&["-Qq"])?;
    installed.extend(tools::installed()?);
    let missing: Vec<_> = lists.wanted().difference(&installed).cloned().collect();
    let (tools, packages): (Vec<&str>, Vec<&str>) = missing
        .iter()
        .map(String::as_str)
        .partition(|name| Tool::parse(name).is_some());
    let in_repos = query(&["-Slq"])?;
    let (from_repos, from_aur): (Vec<_>, Vec<_>) = packages
        .into_iter()
        .partition(|name| in_repos.contains(*name));
    let mut failed = Vec::new();
    let mut one_by_one = |manager, packages: Vec<&str>| {
        for package in packages {
            if let Err(error) = manage(manager, &["-S", "--needed"], false, &[package]) {
                eprintln!("mshell: {package}: {error:#}");
                failed.push(package.to_owned());
            }
        }
    };
    // One that conflicts or is broken stops all of them, so then each has to go alone.
    if !from_repos.is_empty()
        && manage(Manager::Pacman, &["-S", "--needed"], false, &from_repos).is_err()
    {
        one_by_one(Manager::Pacman, from_repos);
    }
    // Cargo comes without a compiler then, which packages of the AUR need too.
    if runs("rustup", &["--version"]) && !runs("rustc", &["--version"]) {
        let status = Command::new("rustup").args(["default", "stable"]).status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("mshell: rustup cannot get the compiler");
        }
    }
    if !from_aur.is_empty() {
        if let Err(error) = get_yay() {
            eprintln!("mshell: no yay: {error:#}");
            failed.extend(from_aur.into_iter().map(str::to_owned));
        } else {
            one_by_one(Manager::Yay, from_aur);
        }
    }
    for package in tools {
        if let Some((tool, name)) = Tool::parse(package)
            && let Err(error) = tool.install(name)
        {
            eprintln!("mshell: {package}: {error:#}");
            failed.push(package.to_owned());
        }
    }
    Ok(failed)
}

/// Lets programs do without root what they are marked for in the lists. Each update of a package takes that away
/// again, also one without mshell, so a hook of pacman repeats it.
pub fn set_capabilities(lists: &Lists) -> Result<()> {
    for (package, capabilities) in lists.capabilities() {
        let program = format!("/usr/bin/{package}");
        let path = format!("{HOOKS}/mshell-{package}.hook");
        let hook = hook(&package, &capabilities);
        let is_set = fs::read_to_string(&path).is_ok_and(|text| text == hook);
        if is_set || !Path::new(&program).is_file() {
            continue;
        }
        println!("=== setcap {capabilities} {program}");
        keep_sudo()?;
        sudo(&["setcap", &capabilities, &program])?;
        sudo(&["mkdir", "-p", HOOKS])?;
        // Last, because with it all counts as done.
        write_as_root(&path, &hook, false)?;
    }
    Ok(())
}

fn hook(package: &str, capabilities: &str) -> String {
    format!(
        "\
# Written by mshell, from `# setcap:` in the package lists.
[Trigger]
Operation = Install
Operation = Upgrade
Type = Path
Target = usr/bin/{package}

[Action]
Description = Setting the capabilities of {package}...
When = PostTransaction
Exec = /usr/bin/setcap {capabilities} /usr/bin/{package}
"
    )
}

/// Installs for this device and puts them in its list.
pub fn install_here(lists: &mut Lists, packages: &[&str]) -> Result<()> {
    manage(Manager::Pacman, &["-S", "--needed"], false, packages)?;
    lists.add(&installed_names(packages)?, false, None);
    lists.save()
}

/// Whether it is there and ends well.
pub fn runs(program: &str, args: &[&str]) -> bool {
    let status = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.is_ok_and(|status| status.success())
}

/// CachyOS has it in its repositories, Arch only in the AUR.
fn get_yay() -> Result<()> {
    if runs("yay", &["--version"]) {
        return Ok(());
    }
    if is_in_repos("yay") {
        return manage(Manager::Pacman, &["-S", "--needed"], false, &["yay"]);
    }
    let folder = Command::new("mktemp").arg("-d").output()?.stdout;
    let folder = String::from_utf8(folder)?;
    let folder = folder.trim();
    ensure!(!folder.is_empty(), "no folder for temporary files");
    let url = "https://aur.archlinux.org/yay-bin.git";
    println!("=== makepkg yay-bin");
    let cloned = Command::new("git")
        .args(["clone", "-q", "--depth=1", url, folder])
        .status()?;
    ensure!(cloned.success(), "cannot clone {url}");
    let built = Command::new("makepkg")
        .args(["-si", "--noconfirm"])
        .current_dir(folder)
        .status()?;
    fs::remove_dir_all(folder)?;
    ensure!(built.success(), "makepkg failed ({built})");
    Ok(())
}

/// What was installed on purpose, for a new list.
pub fn installed_here() -> Result<BTreeSet<String>> {
    let mut packages = query(&["-Qqet"])?;
    packages.extend(tools::installed()?);
    Ok(packages)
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
    let redundant = lists.redundant();
    ensure!(!wanted.is_empty(), "the package lists are empty");
    let tools = tools::installed()?;
    let mut installed = query(&["-Qq"])?;
    installed.extend(tools.iter().cloned());
    let missing: Vec<_> = wanted.difference(&installed).map(String::as_str).collect();
    let listed = lists.listed();
    // Not what another package needs anyway.
    let mut explicit = query(&["-Qqet"])?;
    explicit.extend(tools);
    let unlisted: Vec<_> = explicit.difference(&listed).map(String::as_str).collect();
    let show = |what: &str, packages: &[&str]| {
        println!("{what}: {}", packages.len());
        for package in packages {
            println!("  {package}");
        }
    };
    show("In the lists, but not installed", &missing);
    show("Installed, but in no list", &unlisted);
    let redundant: Vec<_> = redundant
        .iter()
        .filter(|(package, _)| installed.contains(*package))
        .map(|(package, why)| format!("{package}: {why}"))
        .collect();
    if !redundant.is_empty() {
        let redundant: Vec<_> = redundant.iter().map(String::as_str).collect();
        show("Installed, but marked as redundant", &redundant);
    }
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
    set_capabilities(&lists)?;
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
pub fn wait_for_children() -> Result<()> {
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

pub fn sudo(args: &[&str]) -> Result<()> {
    let status = Command::new("sudo").args(args).status()?;
    ensure!(
        status.success(),
        "sudo {} failed ({status})",
        args.join(" ")
    );
    Ok(())
}

pub fn write_as_root(path: &str, text: &str, append: bool) -> Result<()> {
    let mut command = Command::new("sudo");
    command.arg("tee");
    if append {
        command.arg("-a");
    }
    let mut tee = command
        .args(["--", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let mut input = tee.stdin.take().context("no input")?;
    input.write_all(text.as_bytes())?;
    drop(input);
    ensure!(tee.wait()?.success(), "cannot write {path}");
    Ok(())
}

/// Asks for the password once, at the start. A download or a build can take longer than sudo remembers it, and
/// yay needs it only after that, and after pacman had its turn.
pub fn keep_sudo() -> Result<()> {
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
    let installed = query(&["-Qq"])?;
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
        if installed.contains(name) {
            packages.push(name.to_owned());
            continue;
        }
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
