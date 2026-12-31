//! Turns a fresh Arch into this desktop: the dotfiles, their packages, the login screen and the services.
//!
//! It can run again after something failed, and does only what is left.

use std::{
    fs,
    io::{IsTerminal, stdin},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};
use dialoguer::{Confirm, Input, MultiSelect, theme::ColorfulTheme};

use crate::{
    dotfiles::{self, Dotfiles, Settings},
    lists::Lists,
    packages::{self, runs, sudo, write_as_root},
    source::{self, Source},
};

const DOTFILES: &str = "martasskv5/dotFiles";
const MLOCK: &str = "https://github.com/martasskv5/mlock/releases/latest/download/install.sh";
const CACHYOS: &str = "https://mirror.cachyos.org/cachyos-repo.tar.xz";

const NVIDIA: &str = "0x10de";

const GREETD: &str = "\
[terminal]
vt = 1

[default_session]
command = \"cage -s -m last -- /usr/local/bin/mlock --greeter\"
user = \"greeter\"
";

pub const USAGE: &str = "\
  bootstrap [options] [<repository>]
                              Set up a fresh Arch: get the dotfiles, over ssh or else https, and with them the
                              packages, mlock as the login screen, the services and the links.
                              The repository is an address, or <owner>/<name> on GitHub
    -y, --yes                 Ask nothing: everything, with the CachyOS repositories
    --cachyos, --no-cachyos   Add these repositories or not, without asking
    --from <address>/<code>   Take packages from another device first, where `mshell serve` runs and says this
    --without <category>      Leave out this category of the shared packages; can be given again
  init [--current] [<repository>]
                              Create new dotfiles in ~/dotfiles, empty or with the configuration and packages of
                              this device. The repository is where they will be pushed to";

#[derive(Default, Debug, PartialEq)]
struct Options<'a> {
    yes: bool,
    cachyos: Option<bool>,
    without: Vec<&'a str>,
    from: Option<Source>,
    repository: Option<&'a str>,
}

impl<'a> Options<'a> {
    fn parse(args: &[&'a str]) -> Result<Self> {
        let mut options = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match *arg {
                "-y" | "--yes" => options.yes = true,
                "--cachyos" => options.cachyos = Some(true),
                "--no-cachyos" => options.cachyos = Some(false),
                "--without" => options
                    .without
                    .push(args.next().context("no category given")?),
                "--from" => {
                    let source = args.next().context("no other device given")?;
                    options.from = Some(Source::parse(source)?);
                }
                option if option.starts_with('-') => bail!("unknown option `{option}`\n{USAGE}"),
                repository if options.repository.is_none() => options.repository = Some(repository),
                other => bail!("unexpected `{other}`\n{USAGE}"),
            }
        }
        Ok(options)
    }
}

/// Where to clone from, in the order to try.
fn addresses(repository: &str) -> Vec<String> {
    let is_short = repository.split('/').count() == 2
        && !repository.contains([':', '@', '~'])
        && !repository.starts_with(['.', '/']);
    if is_short {
        vec![
            format!("git@github.com:{repository}.git"),
            format!("https://github.com/{repository}.git"),
        ]
    } else {
        vec![repository.to_owned()]
    }
}

/// What failed, but did not stop the rest.
struct Problems(Vec<String>);

impl Problems {
    fn note(&mut self, what: &str, result: Result<()>) {
        if let Err(error) = result {
            eprintln!("mshell: {what}: {error:#}");
            self.0.push(format!("{what}: {error:#}"));
        }
    }
}

pub fn run(args: &[&str]) -> Result<()> {
    if args.iter().any(|arg| matches!(*arg, "-h" | "--help")) {
        println!("{USAGE}");
        return Ok(());
    }
    let options = Options::parse(args)?;
    ensure!(
        Path::new("/etc/pacman.conf").is_file(),
        "this is for Arch and what is based on it"
    );
    let user = output("id", &["-un"])?;
    ensure!(
        user != "root",
        "run this as your user, not as root; it uses sudo where it must"
    );
    ensure!(runs("sudo", &["-V"]), "sudo is missing");
    ensure!(
        options.yes || stdin().is_terminal(),
        "it cannot ask here; --yes takes everything"
    );
    packages::wait_for_children()?;
    packages::keep_sudo()?;
    source::stop_using()?;
    if let Some(source) = &options.from {
        step("Packages of the other device");
        source.fetch()?;
    }
    let result = set_up(&options, &user);
    // Whatever happened: it will not always be there.
    result.and(source::stop_using())
}

fn set_up(options: &Options, user: &str) -> Result<()> {
    let mut problems = Problems(vec![]);
    let use_source = || options.from.as_ref().map_or(Ok(()), Source::use_it);

    step("What the rest needs");
    use_source()?;
    let needed = ["base-devel", "git", "openssh", "curl"];
    sudo(
        &[
            &["pacman", "-Syu", "--needed", "--noconfirm", "--"],
            &needed[..],
        ]
        .concat(),
    )?;

    step("Dotfiles");
    let root = Dotfiles::place()?;
    if root.is_dir() {
        println!("{} is there already and stays as it is", root.display());
    } else {
        get_dotfiles(options, &root)?;
    }
    let is_new = Dotfiles::prepare(&root)?;
    let dotfiles = Dotfiles::open()?;
    let settings = dotfiles.settings()?;
    let mut lists = Lists::load(&dotfiles)?;

    // All questions now, because the rest takes long.
    let add_cachyos = !output("pacman-conf", &["--repo-list"])?.contains("cachyos")
        && match options.cachyos {
            Some(answer) => answer,
            None => confirm(
                options,
                "Add the CachyOS repositories? Some packages are only there. Their script also replaces pacman",
            )?,
        };
    choose_categories(options, &mut lists, is_new)?;
    let count = lists.wanted().len();
    let question = format!("Set up {} with {count} packages?", dotfiles.host);
    if !confirm(options, &question)? {
        println!(
            "Nothing was installed. The dotfiles are in {}",
            root.display()
        );
        return Ok(());
    }
    lists.save()?;

    step("Repositories");
    // Without it 32 bit packages are missing, such as those of Steam.
    problems.note("multilib", enable_multilib());
    if add_cachyos {
        // Without them everything would come from elsewhere, for hours, and not as asked.
        enable_cachyos(&use_source).context(
            "cannot add the CachyOS repositories; try again, or go without them with --no-cachyos",
        )?;
    }

    problems.note("the other device", use_source());

    step("Packages");
    match install_drivers(&mut lists).and_then(|()| packages::install_listed(&lists)) {
        Ok(failed) if failed.is_empty() => {}
        Ok(failed) => problems
            .0
            .push(format!("not installed: {}", failed.join(" "))),
        Err(error) => problems.note("packages", Err(error)),
    }
    problems.note("capabilities", packages::set_capabilities(&lists));

    step("Repositories of others");
    for (place, address) in &settings.clone {
        problems.note(place, get_other(place, address));
    }

    step("Links");
    problems.note("links", dotfiles.link());

    step("Login screen");
    problems.note("mlock", install_mlock());

    step("Services");
    enable(&settings, &mut problems);
    problems.note("shell", use_zsh(user));

    step("Done");
    if is_new {
        println!(
            "hosts/{} is new in the dotfiles. Commit it to keep it.",
            dotfiles.host
        );
    }
    if problems.0.is_empty() {
        println!("Restart to log in to the new desktop.");
        return Ok(());
    }
    println!("These need another look. The same command again tries only what is missing:");
    for problem in &problems.0 {
        println!("  {problem}");
    }
    bail!("not everything worked")
}

fn step(name: &str) {
    println!("\n##### {name}");
}

fn output(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("cannot start {program}"))?;
    ensure!(output.status.success(), "{program} failed");
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn check(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .with_context(|| format!("cannot start {name}"))?;
    ensure!(status.success(), "{name} failed ({status})");
    Ok(())
}

fn confirm(options: &Options, question: &str) -> Result<bool> {
    if options.yes {
        return Ok(true);
    }
    let answer = Confirm::with_theme(&ColorfulTheme::default())
        .with_prompt(question)
        .default(true)
        .interact()?;
    Ok(answer)
}

fn get_dotfiles(options: &Options, root: &Path) -> Result<()> {
    let mut repository = options.repository.unwrap_or(DOTFILES).to_owned();
    loop {
        for address in addresses(&repository) {
            if clone(&address, root) {
                return push_with_ssh(&address, root);
            }
        }
        ensure!(!options.yes, "cannot clone {repository}");
        repository = Input::with_theme(&ColorfulTheme::default())
            .with_prompt("Another repository, as an address or <owner>/<name> on GitHub")
            .interact_text()?;
    }
}

fn clone(address: &str, to: &Path) -> bool {
    if address.starts_with("git@") && !has_ssh_key() {
        println!("no ssh key here, so not from {address}");
        return false;
    }
    println!("=== git clone {address}");
    let status = Command::new("git")
        .args(["clone", "--", address])
        .arg(to)
        .status();
    status.is_ok_and(|status| status.success())
}

/// Without one ssh would only ask questions and then fail.
fn has_ssh_key() -> bool {
    if runs("ssh-add", &["-l"]) {
        return true;
    }
    let folder = dotfiles::home().map(|home| home.join(".ssh"));
    let files = folder.ok().and_then(|folder| fs::read_dir(folder).ok());
    files.into_iter().flatten().flatten().any(|file| {
        // Only keys start like this.
        fs::read(file.path()).is_ok_and(|text| text.starts_with(b"-----BEGIN"))
    })
}

/// GitHub takes no password over https, so changes can only go back over ssh.
fn push_with_ssh(address: &str, root: &Path) -> Result<()> {
    let Some(path) = address.strip_prefix("https://github.com/") else {
        return Ok(());
    };
    let address = format!("git@github.com:{path}");
    check(
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["remote", "set-url", "--push", "origin", &address]),
    )
}

fn choose_categories(options: &Options, lists: &mut Lists, is_new: bool) -> Result<()> {
    let categories = lists.shared_categories();
    if !options.without.is_empty() {
        let names = options.without.iter().map(|name| lists.category(name));
        let names = names.collect::<Result<Vec<_>>>()?;
        lists.set_without(&names);
    } else if !options.yes && !categories.is_empty() {
        let items: Vec<_> = categories
            .iter()
            .map(|(name, count, _)| format!("{name} ({count})"))
            .collect();
        let taken: Vec<_> = categories.iter().map(|(_, _, taken)| *taken).collect();
        if !is_new {
            println!("The packages of its own list come in any case.");
        }
        let chosen = MultiSelect::with_theme(&ColorfulTheme::default())
            .with_prompt("Shared packages for this device (space switches, enter goes on)")
            .items(&items)
            .defaults(&taken)
            .interact()?;
        let left_out: Vec<_> = categories
            .into_iter()
            .enumerate()
            .filter(|(at, _)| !chosen.contains(at))
            .map(|(_, (name, ..))| name)
            .collect();
        lists.set_without(&left_out);
    }
    Ok(())
}

fn enable_multilib() -> Result<()> {
    let repos = output("pacman-conf", &["--repo-list"])?;
    if repos.lines().any(|repo| repo == "multilib") {
        return Ok(());
    }
    println!("adding multilib");
    let text = "\n[multilib]\nInclude = /etc/pacman.d/mirrorlist\n";
    write_as_root("/etc/pacman.conf", text, true)?;
    sudo(&["pacman", "-Syu", "--noconfirm"])
}

/// Downloads into a folder of its own, which goes afterwards.
fn with_download(url: &str, act: impl FnOnce(&Path, &str) -> Result<()>) -> Result<()> {
    let folder = output("mktemp", &["-d"])?;
    let folder = Path::new(&folder);
    let name = url.rsplit('/').next().unwrap_or_default();
    println!("=== curl {url}");
    let result = check(
        Command::new("curl")
            .args(["-fsSL", "--proto", "=https", "-o", name, url])
            .current_dir(folder),
    )
    .and_then(|()| act(folder, name));
    // The script of CachyOS runs as root there.
    sudo(&["rm", "-rf", "--", &folder.to_string_lossy()])?;
    result
}

/// With their own script, which finds out what this processor can do.
fn enable_cachyos(use_source: &dyn Fn() -> Result<()>) -> Result<()> {
    with_download(CACHYOS, |folder, name| {
        check(Command::new("tar").args(["-xf", name]).current_dir(folder))?;
        // Many networks block the port that it asks the key server on by default.
        let path = folder.join("cachyos-repo/cachyos-repo.sh");
        let text = fs::read_to_string(&path)?;
        let text = text.replace("--keyserver keyserver.", "--keyserver hkps://keyserver.");
        // We do this below, when the new repositories can come from another device too.
        let text = text.replace("\n    pacman -Syu\n}", "\n}");
        fs::write(&path, text)?;
        let mut script = Command::new("sudo");
        script
            .arg("./cachyos-repo.sh")
            .current_dir(folder.join("cachyos-repo"));
        // It asks again and has no option against that. "yes" ends when the script does.
        let mut yes = Command::new("yes").stdout(Stdio::piped()).spawn()?;
        script.stdin(yes.stdout.take().context("no output")?);
        let result = check(&mut script);
        // Drops our end of the pipe.
        drop(script);
        yes.wait()?;
        result
    })?;
    use_source()?;
    // Replaces what is here with what was built for this processor.
    sudo(&["pacman", "-Syu", "--noconfirm"])
}

/// The makers of the graphics cards here, as PCI numbers.
fn graphics() -> Vec<String> {
    let cards = fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten();
    let vendors =
        cards.filter_map(|card| fs::read_to_string(card.path().join("device/vendor")).ok());
    let mut vendors: Vec<_> = vendors.map(|vendor| vendor.trim().to_owned()).collect();
    vendors.sort_unstable();
    vendors.dedup();
    vendors
}

/// The package with the Vulkan driver, which the login screen needs. A fresh Arch may have none.
fn driver_for(vendor: &str) -> Option<&'static str> {
    match vendor {
        "0x8086" => Some("vulkan-intel"),
        "0x1002" => Some("vulkan-radeon"),
        // Which one fits depends on the kernel and the card.
        NVIDIA => None,
        // Virtual machines: the processor draws.
        _ => Some("vulkan-swrast"),
    }
}

fn install_drivers(lists: &mut Lists) -> Result<()> {
    let vendors = graphics();
    let mut drivers: Vec<_> = vendors
        .iter()
        .filter_map(|vendor| driver_for(vendor))
        .collect();
    drivers.dedup();
    if drivers.is_empty() {
        return Ok(());
    }
    packages::install_here(lists, &drivers)
}

fn get_other(place: &str, address: &str) -> Result<()> {
    let to = dotfiles::home()?.join(place);
    if to.exists() {
        return Ok(());
    }
    println!("=== git clone {address}");
    // Only to use them, so their past does not matter.
    check(
        Command::new("git")
            .args(["clone", "-q", "--depth=1", "--", address])
            .arg(to),
    )
}

/// With its own script. It keeps configuration that was changed.
fn install_mlock() -> Result<()> {
    // What it is linked with, and polkit, without which cage may not use the screen.
    let needed = [
        "greetd",
        "cage",
        "polkit",
        "libxkbcommon",
        "vulkan-icd-loader",
        "wayland",
    ];
    sudo(
        &[
            &["pacman", "-S", "--needed", "--noconfirm", "--"],
            &needed[..],
        ]
        .concat(),
    )?;
    let config = Path::new("/etc/mlock/config.toml");
    let is_new = !config.exists();
    with_download(MLOCK, |folder, name| {
        check(Command::new("sh").arg(name).current_dir(folder))
    })?;
    if is_new && Path::new("/usr/bin/niri-session").exists() {
        let text = fs::read_to_string(config)?;
        let text = text.replace(
            "command = [\"start-hyprland\"]",
            "command = [\"niri-session\"]",
        );
        write_as_root("/etc/mlock/config.toml", &text, false)?;
    }

    // Without a driver there would be no way in but the other consoles.
    ensure!(
        has_vulkan(),
        "no Vulkan driver for this graphics card, so the login screen stays as it was. Install one and run this again"
    );
    let greetd = "/etc/greetd/config.toml";
    let now = fs::read_to_string(greetd).unwrap_or_default();
    if !now.contains("mlock") {
        sudo(&[
            "cp",
            "--backup=numbered",
            greetd,
            "/etc/greetd/config.toml.bak",
        ])?;
        write_as_root(greetd, GREETD, false)?;
    }
    // Otherwise programs ask for the password of the keyring after each login.
    let pam = "/etc/pam.d/greetd";
    let now = fs::read_to_string(pam).unwrap_or_default();
    if Path::new("/usr/lib/security/pam_gnome_keyring.so").exists()
        && !now.contains("pam_gnome_keyring")
    {
        let text = "-auth      optional     pam_gnome_keyring.so\n\
                    -session   optional     pam_gnome_keyring.so auto_start\n";
        write_as_root(pam, text, true)?;
    }
    // Only one can be the display manager.
    if let Ok(unit) = fs::read_link("/etc/systemd/system/display-manager.service") {
        let unit = unit.file_name().unwrap_or_default().to_string_lossy();
        if unit != "greetd.service" {
            sudo(&["systemctl", "disable", &unit])?;
        }
    }
    sudo(&["systemctl", "enable", "greetd.service"])
}

/// Some driver is not enough: the lists can bring that of another card.
fn has_vulkan() -> bool {
    graphics().iter().any(|vendor| match driver_for(vendor) {
        Some(package) => runs("pacman", &["-Q", package]),
        // It has two parts, and one of them is in the kernel.
        None => runs("pacman", &["-Q", "nvidia-utils"]) && runs("modinfo", &["nvidia"]),
    })
}

fn enable(settings: &Settings, problems: &mut Problems) {
    for (units, is_user) in [(&settings.services, false), (&settings.user_services, true)] {
        for unit in units {
            let user: &[&str] = if is_user { &["--user"] } else { &[] };
            // Not all devices have all of them.
            if !runs("systemctl", &[user, &["cat", unit]].concat()) {
                println!("no {unit} here");
                continue;
            }
            let args = [user, &["enable", unit]].concat();
            let result = if is_user {
                check(Command::new("systemctl").args(&args))
            } else {
                sudo(&[&["systemctl"], &args[..]].concat())
            };
            problems.note(unit, result);
        }
    }
}

/// If the dotfiles have a configuration for it.
fn use_zsh(user: &str) -> Result<()> {
    let zsh = "/usr/bin/zsh";
    if !dotfiles::home()?.join(".zshrc").is_file() || !Path::new(zsh).exists() {
        return Ok(());
    }
    if output("getent", &["passwd", user])?.ends_with("/zsh") {
        return Ok(());
    }
    sudo(&["chsh", "-s", zsh, user])
}

const GITIGNORE: &str = "*.bak.*\n";
const README: &str = "\
# dotfiles

Made with `mshell init`.

- `shared` is linked into `~/.config` on all devices, `hosts/<hostname>/apps` only on one.
- `home` is linked into the home folder.
- `packages` lists what is installed on all devices, and on each one.

`mshell link` makes the links, and `mshell bootstrap <repository>` sets up a new device.
";
/// What `collect` leaves out in new dotfiles: secrets, and what programs keep for themselves.
const SKIP: &[&str] = &[
    "*.bak.*",
    "*chrom*",
    "1Password",
    "Bitwarden*",
    "BraveSoftware",
    "Code*",
    "JetBrains",
    "dconf",
    "discord",
    "filezilla",
    "gcloud",
    "gh",
    "github-copilot",
    "infisical",
    "keepass*",
    "microsoft-edge*",
    "mozilla",
    "op",
    "pulse",
    "rclone",
    "remmina",
    "sops",
    "spotify",
    "systemd",
    "teamviewer",
    "vesktop",
    "zen",
];

pub fn init(args: &[&str]) -> Result<()> {
    let (mut current, mut repository) = (false, None);
    for arg in args {
        match *arg {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--current" => current = true,
            other if !other.starts_with('-') && repository.is_none() => repository = Some(other),
            other => bail!("unexpected `{other}`\n{USAGE}"),
        }
    }
    let root = Dotfiles::place()?;
    let is_free =
        !root.exists() || fs::read_dir(&root).is_ok_and(|mut files| files.next().is_none());
    ensure!(
        is_free,
        "{} is there already, move it away first",
        root.display()
    );
    for folder in ["shared", "home", "packages"] {
        fs::create_dir_all(root.join(folder))?;
        // git does not keep empty folders.
        fs::write(root.join(folder).join(".gitkeep"), "")?;
    }
    Dotfiles::prepare(&root)?;
    let dotfiles = Dotfiles::open()?;
    let settings = Settings {
        main_host: Some(dotfiles.host.clone()),
        collect_skip: SKIP.iter().map(|name| (*name).to_owned()).collect(),
        ..Settings::default()
    };
    let settings = serde_json::to_string_pretty(&settings)? + "\n";
    fs::write(root.join("mshell.json"), settings)?;
    fs::write(root.join(".gitignore"), GITIGNORE)?;
    fs::write(root.join("README.md"), README)?;
    check(
        Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .arg(&root),
    )?;
    if let Some(repository) = repository {
        let address = addresses(repository).swap_remove(0);
        check(
            Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["remote", "add", "origin", &address]),
        )?;
    }
    if current {
        dotfiles.collect(true)?;
        dotfiles.collect_home()?;
        let mut lists = Lists::load(&dotfiles)?;
        let packages: Vec<_> = packages::installed_here()?.into_iter().collect();
        // This is the main device, so its configuration is shared too.
        lists.add(&packages, true, None);
        lists.save()?;
    }
    println!(
        "\nThe new dotfiles are in {}. Nothing is committed.",
        root.display()
    );
    if current {
        println!("Look through them for passwords and tokens before you do that.");
    }
    println!("Then `mshell link` puts links to them where the programs look.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_comes_first() {
        let github = [
            "git@github.com:me/dots.git",
            "https://github.com/me/dots.git",
        ];
        assert_eq!(addresses("me/dots"), github);
        for address in [
            "https://codeberg.org/me/dots",
            "git@host:me/dots",
            "/srv/dots",
            "./a",
            "../b",
        ] {
            assert_eq!(addresses(address), [address]);
        }
    }

    #[test]
    fn options_can_be_repeated() {
        let args = [
            "--without",
            "games",
            "--no-cachyos",
            "me/dots",
            "--without",
            "fonts",
        ];
        let options = Options {
            cachyos: Some(false),
            without: vec!["games", "fonts"],
            repository: Some("me/dots"),
            ..Options::default()
        };
        assert_eq!(Options::parse(&args).unwrap(), options);
        assert!(Options::parse(&["a/b", "c/d"]).is_err());
        assert!(Options::parse(&["--without"]).is_err());
    }
}
