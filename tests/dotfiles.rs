//! Runs mshell on made-up dotfiles, with a pacman, yay and sudo that only pretend.

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

use tempfile::TempDir;

/// Installed packages are lines of `$DB`. `new` and `old` are in the repositories. Removing `old` with
/// `-Rcs` also takes `bat` along.
const PACMAN: &str = r#"#!/bin/sh
for last; do :; done
case $1 in
-Qqd) cat "$DB.deps" 2>/dev/null ;;
-Si) [ "$last" = new ] || [ "$last" = old ] ;;
-Qq) if [ $# = 1 ]; then cat "$DB"; else grep -x "$last" "$DB"; fi ;;
-Qqet) cat "$DB" ;;
-Qqg) exit 1 ;;
-S) [ "$last" != broken ] && echo "$last" >>"$DB" ;;
-R) grep -qx "$last" "$DB" && sed -i "/^$last\$/d" "$DB" ;;
-Rcs) sed -i "/^$last\$/d; /^bat\$/d" "$DB" ;;
esac
"#;

/// Installed tools are lines of `$DB.uv`.
const UV: &str = r#"#!/bin/sh
case "$2" in
dir) echo /nowhere ;;
list) sed 's/$/ v1.0/' "$DB.uv" 2>/dev/null ;;
install) echo "$3" >>"$DB.uv" ;;
upgrade) echo "uv $*" >>"$HOME/log" ;;
uninstall) sed -i "/^$3\$/d" "$DB.uv" ;;
esac
"#;

struct Device {
    dir: TempDir,
    host: String,
}

impl Device {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = fs::read_to_string("/etc/hostname").unwrap();
        let device = Self {
            dir,
            host: host.trim().to_owned(),
        };
        device.write("dotfiles/packages/shared.txt", "# for all\nbat\n");
        device.write(&device.list(), "old\n");
        device.write("dotfiles/packages/other.txt", "vim\n");
        device.write("db", "bat\nold\n");
        device.program("pacman", PACMAN);
        device.program(
            "yay",
            "#!/bin/sh\necho \"yay $*\" >>\"$HOME/log\"\nexec pacman \"$@\"\n",
        );
        device.program(
            "sudo",
            "#!/bin/sh\necho \"$*\" >>\"$HOME/log\"\ncase $1 in -v | mkdir | rm) ;; *) exec \"$@\" ;; esac\n",
        );
        device.program("uv", UV);
        for missing in ["pnpm", "cargo", "dotnet"] {
            device.program(missing, "#!/bin/sh\nexit 1\n");
        }
        device.program("systemctl", "#!/bin/sh\n");
        device
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn list(&self) -> String {
        format!("dotfiles/packages/{}.txt", self.host)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap()
    }

    fn program(&self, name: &str, text: &str) {
        let path = format!("bin/{name}");
        self.write(&path, text);
        fs::set_permissions(self.path(&path), fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let path = format!("{}:/usr/bin", self.path("bin").display());
        let output = Command::new(env!("CARGO_BIN_EXE_mshell"))
            .args(args)
            .env_remove("MSHELL_DOTFILES")
            .env("HOME", self.dir.path())
            .env("DB", self.path("db"))
            .env("PATH", path)
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        (output.status.success(), text)
    }

    /// The shared list, that of this device and that of the other one.
    fn lists(&self) -> [String; 3] {
        let [shared, other] = ["shared", "other"].map(|n| format!("dotfiles/packages/{n}.txt"));
        [shared, self.list(), other].map(|path| self.read(&path))
    }
}

#[test]
fn installing_changes_the_lists() {
    let device = Device::new();
    assert!(device.run(&["install", "new", "from-aur"]).0);
    let log =
        "-v\npacman -S --needed --noconfirm -- new\nyay -S --needed --noconfirm -- from-aur\n";
    assert_eq!(device.read("log"), log);
    assert_eq!(device.lists()[1], "from-aur\nnew\nold\n");

    // Already there, so only the lists change.
    assert!(device.run(&["install", "--shared", "new"]).0);
    assert_eq!(device.read("log"), log);
    let lists = ["# for all\nbat\nnew\n", "from-aur\nold\n", "vim\n"];
    assert_eq!(device.lists(), lists);

    assert!(!device.run(&["install", "-p", "broken"]).0);
    assert_eq!(device.lists(), lists);
}

#[test]
fn categories_stay_with_their_packages() {
    let device = Device::new();
    let shared = "# for all\n\n## CLI tools\nbat\n\n## Development\ngit\n";
    device.write("dotfiles/packages/shared.txt", shared);
    assert!(!device.run(&["install", "-k", "clo", "new"]).0);
    assert!(!device.path("log").exists());
    assert!(device.run(&["install", "-s", "-k", "cli", "new"]).0);
    let text = "# for all\n\n## CLI tools\nbat\nnew\n\n## Development\ngit\n";
    assert_eq!(device.lists()[0], text);
    // The other device keeps it, in the same place.
    assert!(device.run(&["remove", "new"]).0);
    assert_eq!(device.lists()[0], shared);
    assert_eq!(device.lists()[2], "vim\n\n## CLI tools\nnew\n");
}

#[test]
fn force_downloads_again() {
    let device = Device::new();
    device.write("db.deps", "new\n");
    assert!(device.run(&["install", "-f", "new", "from-aur"]).0);
    let cache = "/var/cache/pacman/mshell-fresh";
    let expected = format!(
        "-v\nmkdir -p {cache}\npacman -S --cachedir {cache} --noconfirm -- new\nrm -rf {cache}\n\
         pacman -D --asexplicit -- new\nmkdir -p {cache}\n\
         yay -S --cachedir {cache} --redownload --rebuild --answerclean All --noconfirm -- from-aur\n\
         rm -rf {cache}\n"
    );
    assert_eq!(device.read("log"), expected);
}

#[test]
fn update_takes_the_tools_only_when_told() {
    let device = Device::new();
    device.write("db.uv", "ruff\n");
    assert!(device.run(&["update"]).0);
    let plain = "-v\npacman -Syu --noconfirm\nyay -Syu --noconfirm\n";
    assert_eq!(device.read("log"), plain);
    device.write("log", "");
    assert!(device.run(&["update", "-f", "-t"]).0);
    let all = "-v\npacman -Syyu --noconfirm\nyay -Syu --noconfirm\nuv tool upgrade ruff\n";
    assert_eq!(device.read("log"), all);
}

#[test]
fn removing_changes_the_lists() {
    let device = Device::new();
    assert!(!device.run(&["remove", "vim"]).0);
    assert_eq!(device.lists(), ["# for all\nbat\n", "old\n", "vim\n"]);
    // The other device keeps bat.
    assert!(device.run(&["remove", "-r", "old"]).0);
    assert_eq!(device.lists(), ["# for all\n", "", "bat\nvim\n"]);
}

#[test]
fn tools_have_a_prefix() {
    let device = Device::new();
    assert!(device.run(&["install", "uv:ruff", "new"]).0);
    assert_eq!(device.lists()[1], "new\nold\nuv:ruff\n");
    assert_eq!(
        device.read("log"),
        "-v\npacman -S --needed --noconfirm -- new\n"
    );
    assert!(device.run(&["install", "-s", "uv:ruff"]).0);
    assert_eq!(device.lists()[0], "# for all\nbat\nuv:ruff\n");
    assert!(device.run(&["remove", "uv:ruff"]).0);
    let lists = ["# for all\nbat\n", "new\nold\n", "uv:ruff\nvim\n"];
    assert_eq!(device.lists(), lists);
    assert!(!device.run(&["install", "cargo:broken"]).0);
    assert_eq!(device.lists(), lists);
}

#[test]
fn packages_compares_with_the_lists() {
    let device = Device::new();
    device.write("db", "old\nextra\n");
    device.write("db.uv", "ruff\n");
    let (worked, text) = device.run(&["packages"]);
    assert!(worked);
    assert_eq!(
        text,
        "In the lists, but not installed: 1\n  bat\nInstalled, but in no list: 2\n  extra\n  uv:ruff\n"
    );
    assert!(!device.path("log").exists());
}

#[test]
fn linking_keeps_what_was_there() {
    let device = Device::new();
    let host = format!("dotfiles/hosts/{}", device.host);
    device.write("dotfiles/shared/kitty/kitty.conf", "shared");
    device.write("dotfiles/shared/kanshi/config", "shared");
    device.write(&format!("{host}/apps/kanshi/config"), "device");
    device.write("dotfiles/shared/systemd/user/a.service", "");
    device.write("dotfiles/shared/systemd/user/b.wants/a.service", "");
    device.write("dotfiles/home/.zshrc", "new");
    device.write(".zshrc", "old");
    device.write(".config/kitty/kitty.conf", "old");
    symlink("/nowhere", device.path(".config/kanshi")).unwrap();

    assert!(device.run(&["link"]).0);
    assert_eq!(device.read(".config/kitty/kitty.conf"), "shared");
    assert_eq!(device.read(".config/kanshi/config"), "device");
    assert_eq!(device.read(".zshrc"), "new");
    assert!(device.path(".config/host/niri").is_dir());
    assert!(device.path(".config/systemd/user/a.service").is_symlink());
    assert!(!device.path(".config/systemd/user/b.wants").exists());
    let kept = |folder: &Path| {
        let names = fs::read_dir(folder).unwrap();
        let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.filter(|name| name.contains(".bak.")).count()
    };
    assert_eq!(kept(device.dir.path()), 1);
    assert_eq!(kept(&device.path(".config")), 1);

    // Nothing left to do.
    let (worked, text) = device.run(&["link"]);
    assert!(worked);
    assert_eq!(text.lines().count(), 1, "{text}");
}

#[test]
fn collecting_copies_what_is_new() {
    let device = Device::new();
    device.write(".config/new/a", "a");
    device.write(".config/zen/a", "a");
    device.write(".config/niri/a", "changed");
    device.write("dotfiles/shared/niri/a", "a");
    device.write(".config/same/a", "a");
    device.write("dotfiles/shared/same/a", "a");
    let settings =
        r#"{ "main_host": "other", "collect_skip": ["ze*"], "merge_by_hand": ["niri"] }"#;
    device.write("dotfiles/mshell.json", settings);
    let place = format!("hosts/{}/apps/new", device.host);
    let expected = format!("COPY new -> {place}\nMERGE BY HAND niri\nSKIP zen\n");

    assert_eq!(device.run(&["collect"]), (true, expected.clone()));
    assert!(!device.path("dotfiles/hosts").exists());
    assert_eq!(device.run(&["collect", "go"]), (true, expected));
    assert_eq!(device.read(&format!("dotfiles/{place}/a")), "a");

    // On the main device it is for all.
    let settings = format!(r#"{{ "main_host": "{}" }}"#, device.host);
    device.write("dotfiles/mshell.json", &settings);
    let (_, text) = device.run(&["collect"]);
    assert_eq!(text, "COPY new -> shared/new\nCOPY zen -> shared/zen\n");
}

#[test]
fn init_makes_dotfiles_that_link() {
    let device = Device::new();
    assert!(!device.run(&["init"]).0, "never over existing ones");
    fs::rename(device.path("dotfiles"), device.path("old")).unwrap();
    device.write(".config/kitty/kitty.conf", "mine");
    device.write(".config/gh/hosts.yml", "secret");
    device.write(".zshrc", "mine");
    assert!(device.run(&["init", "--current", "me/dots"]).0);
    assert_eq!(device.read("dotfiles/shared/kitty/kitty.conf"), "mine");
    assert_eq!(device.read("dotfiles/home/.zshrc"), "mine");
    assert!(!device.path("dotfiles/shared/gh").exists());
    assert_eq!(device.read("dotfiles/packages/shared.txt"), "bat\nold\n");
    let config = device.read("dotfiles/.git/config");
    assert!(config.contains("git@github.com:me/dots.git"), "{config}");

    assert!(device.run(&["link"]).0);
    assert!(device.path(".config/kitty").is_symlink());
    assert!(device.path(".zshrc").is_symlink());
    assert!(!device.path(".gitkeep").exists());
}

#[test]
fn packages_shows_what_is_marked() {
    let device = Device::new();
    device.write(
        "dotfiles/packages/shared.txt",
        "bat # redundant: use less\nvim # redundant: no\n",
    );
    let (_, text) = device.run(&["packages"]);
    assert_eq!(
        text,
        "In the lists, but not installed: 0\nInstalled, but in no list: 0\n\
         Installed, but marked as redundant: 1\n  bat: use less\n"
    );
}

#[test]
fn installing_sets_capabilities() {
    let device = Device::new();
    // Only writes down what it would do, because these paths are real.
    device.program(
        "sudo",
        "#!/bin/sh\necho \"$*\" >>\"$HOME/log\"\n[ \"$1\" = tee ] && cat >>\"$HOME/log\"\nexit 0\n",
    );
    let marked = "sh # setcap: cap_net_raw+pe\nno-such-program # setcap: cap_net_raw+pe\n";
    device.write("dotfiles/packages/shared.txt", marked);
    device.write("db", "sh\nno-such-program\nold\n");
    assert!(device.run(&["packages", "sync"]).0);
    let log = device.read("log");
    assert!(log.starts_with("-v\nsetcap cap_net_raw+pe /usr/bin/sh\n"));
    assert!(log.contains("tee -- /etc/pacman.d/hooks/mshell-sh.hook\n"));
    assert!(log.contains("\nExec = /usr/bin/setcap cap_net_raw+pe /usr/bin/sh\n"));
    assert!(!log.contains("no-such-program"));
    // The mark is still there, and only one list has the package.
    assert!(device.run(&["install", "--shared", "sh"]).0);
    assert_eq!(device.lists()[0], marked);
}

#[test]
fn check_names_only_what_this_device_uses() {
    let device = Device::new();
    let git = |folder: &str, args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(device.path(folder))
            .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
            .args(args)
            .env("HOME", device.dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        output.stdout
    };
    let commit = |folder: &str| {
        git(folder, &["add", "-A"]);
        git(folder, &["commit", "-qm", "a"]);
    };
    // https leads to the folder `server`. Over ssh there is nothing.
    let server = device.path("server");
    device.write(
        ".gitconfig",
        &format!(
            "[url \"{}\"]\n\tinsteadOf = https://example.invalid/\n[init]\n\tdefaultBranch = main\n",
            server.display()
        ),
    );
    device.program("ssh", "#!/bin/sh\nexit 1\n");
    let release = |tag: &str| {
        let text = format!("#!/bin/sh\nprintf https://example.invalid/releases/tag/{tag}\n");
        device.program("curl", &text);
    };
    release(concat!("v", env!("CARGO_PKG_VERSION")));
    device.program(
        "notify-send",
        "#!/bin/sh\nshift 3\nprintf '%s\\n' \"$@\" >>\"$HOME/log\"\n",
    );
    let host = &device.host;

    git("dotfiles", &["init", "-q"]);
    // No remote yet. Without a terminal the error is a notification.
    assert!(!device.run(&["check"]).0);
    assert!(device.read("log").contains("could not check everything"));
    fs::remove_file(device.path("log")).unwrap();
    commit("dotfiles");
    git("", &["clone", "-q", "dotfiles", "server"]);
    let origin = "git@example.invalid:";
    git("dotfiles", &["remote", "add", "origin", origin]);
    git("dotfiles", &["config", "branch.main.remote", "origin"]);
    git(
        "dotfiles",
        &["config", "branch.main.merge", "refs/heads/main"],
    );

    // Commits of this device are nothing new, nor are changes for others.
    device.write("dotfiles/shared/mine", "");
    commit("dotfiles");
    device.write("server/hosts/another/a", "");
    device.write("server/packages/other.txt", "");
    device.write("server/README.md", "");
    commit("server");
    let (worked, text) = device.run(&["check"]);
    assert!(worked);
    assert!(text.contains("up to date"), "{text}");
    assert!(text.contains("nothing new"), "{text}");
    assert!(device.run(&["check", "--notify"]).0);
    assert!(!device.path("log").exists());

    let own = format!("hosts/{host}/niri/a b");
    device.write(&format!("server/{own}"), "");
    device.write("server/shared/a&b", "");
    device.write("server/packages/shared.txt", "");
    commit("server");
    release("v999.0.0");
    let before = git("dotfiles", &["rev-parse", "HEAD"]);
    let (worked, text) = device.run(&["check"]);
    assert!(worked);
    assert!(text.contains("mshell 999.0.0 is out"), "{text}");
    let files = format!("3 changed files to pull\n  {own}\n  packages/shared.txt\n  shared/a&b\n");
    assert!(text.ends_with(&files), "{text}");
    assert_eq!(git("dotfiles", &["rev-parse", "HEAD"]), before);
    assert!(git("dotfiles", &["status", "--porcelain"]).is_empty());

    assert!(device.run(&["check", "--notify"]).0);
    let log = device.read("log");
    assert!(log.starts_with("mshell 999.0.0 is out\n"), "{log}");
    assert!(
        log.ends_with("packages/shared.txt\nshared/a&amp;b\n"),
        "{log}"
    );
}
