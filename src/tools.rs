//! Programs from the package managers of languages. The lists name them with a prefix: `uv:ruff`,
//! `pnpm:@angular/cli`, `cargo:rustlings`, `dotnet:dotnet-script`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tool {
    Uv,
    Pnpm,
    Cargo,
    Dotnet,
}

impl Tool {
    const ALL: [Self; 4] = [Self::Uv, Self::Pnpm, Self::Cargo, Self::Dotnet];

    /// Also the prefix.
    fn program(self) -> &'static str {
        match self {
            Self::Uv => "uv",
            Self::Pnpm => "pnpm",
            Self::Cargo => "cargo",
            Self::Dotnet => "dotnet",
        }
    }

    /// Nothing for a package of pacman; their names have no colon.
    pub fn parse(package: &str) -> Option<(Self, &str)> {
        let (prefix, name) = package.split_once(':')?;
        let tool = Self::ALL.into_iter().find(|t| t.program() == prefix)?;
        (!name.is_empty()).then_some((tool, name))
    }

    pub fn install(self, name: &str) -> Result<()> {
        self.run(
            match self {
                Self::Uv => &["tool", "install"],
                Self::Pnpm => &["add", "-g"],
                Self::Cargo => &["install"],
                Self::Dotnet => &["tool", "install", "-g"],
            },
            name,
        )
    }

    pub fn remove(self, name: &str) -> Result<()> {
        self.run(
            match self {
                Self::Uv => &["tool", "uninstall"],
                Self::Pnpm => &["remove", "-g"],
                Self::Cargo => &["uninstall"],
                Self::Dotnet => &["tool", "uninstall", "-g"],
            },
            name,
        )
    }

    /// Only for one that is here.
    pub fn reinstall(self, name: &str) -> Result<()> {
        self.run(
            match self {
                // `install` would forget what else was installed with it.
                Self::Uv => &["tool", "upgrade", "--reinstall"],
                Self::Pnpm => &["add", "-g", "--force"],
                Self::Cargo => &["install", "--force"],
                // It cannot do more.
                Self::Dotnet => &["tool", "update", "-g", "--no-http-cache"],
            },
            name,
        )
    }

    fn update(self, name: &str) -> Result<()> {
        self.run(
            match self {
                Self::Uv => &["tool", "upgrade"],
                Self::Pnpm => &["update", "-g", "--latest"],
                Self::Cargo => &["install"],
                Self::Dotnet => &["tool", "update", "-g"],
            },
            name,
        )
    }

    fn run(self, args: &[&str], name: &str) -> Result<()> {
        let program = self.program();
        println!("=== {program} {} {name}", args.join(" "));
        let status = self
            .command()?
            .args(args)
            .arg(name)
            .status()
            .with_context(|| format!("cannot start {program}, is it installed?"))?;
        ensure!(status.success(), "{program} failed ({status})");
        Ok(())
    }

    pub fn has(self, name: &str) -> Result<bool> {
        Ok(self.installed()?.iter().any(|installed| installed == name))
    }

    fn installed(self) -> Result<Vec<String>> {
        Ok(match self {
            Self::Uv => {
                let Some(folder) = self.ask(&["tool", "dir"]) else {
                    return Ok(vec![]);
                };
                let names = self.ask(&["tool", "list"]).unwrap_or_default();
                of_uv(&names, &PathBuf::from(folder.trim()))
            }
            Self::Pnpm => match self.ask(&["ls", "-g", "--depth=0", "--json"]) {
                Some(text) => of_pnpm(&text).context("unexpected answer of pnpm")?,
                None => vec![],
            },
            Self::Cargo => of_cargo(&self.ask(&["install", "--list"]).unwrap_or_default()),
            Self::Dotnet => match self.ask(&["tool", "list", "-g", "--format", "json"]) {
                Some(text) => of_dotnet(&text).context("unexpected answer of dotnet")?,
                None => vec![],
            },
        })
    }

    /// pnpm only installs globally into a folder it is told, which must be in the path. The shell of a new
    /// device does not do that yet.
    fn command(self) -> Result<Command> {
        let mut command = Command::new(self.program());
        if self == Self::Pnpm && std::env::var_os("PNPM_HOME").is_none() {
            let home = std::env::home_dir().context("no home folder")?;
            let folder = home.join(".local/share/pnpm");
            let path = std::env::var_os("PATH").unwrap_or_default();
            let bin = [folder.join("bin"), folder.clone()];
            let path = std::env::join_paths(bin.into_iter().chain(std::env::split_paths(&path)))?;
            command.env("PNPM_HOME", folder).env("PATH", path);
        }
        Ok(command)
    }

    /// Nothing if it is not there, or has no global folder yet.
    fn ask(self, args: &[&str]) -> Option<String> {
        let output = self
            .command()
            .ok()?
            .args(args)
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        (output.status.success() && !text.trim().is_empty()).then_some(text)
    }
}

/// With their prefix. Without those built from a local folder or a repository: another device could not
/// get them by their name, or would get a stranger's package.
pub fn installed() -> Result<BTreeSet<String>> {
    // At the same time, because some take a second.
    let answers = thread::scope(|scope| {
        let asked = Tool::ALL.map(|tool| (tool, scope.spawn(move || tool.installed())));
        asked.map(|(tool, answer)| (tool, answer.join()))
    });
    let mut all = BTreeSet::new();
    for (tool, answer) in answers {
        let names = answer.map_err(|_| anyhow!("cannot list {}", tool.program()))??;
        all.extend(
            names
                .iter()
                .map(|name| format!("{}:{name}", tool.program())),
        );
    }
    Ok(all)
}

/// All of them. One that fails does not keep the others from it.
pub fn update() -> Result<()> {
    let mut failed = Vec::new();
    for package in installed()? {
        if let Some((tool, name)) = Tool::parse(&package)
            && let Err(error) = tool.update(name)
        {
            eprintln!("mshell: {error:#}");
            failed.push(package.clone());
        }
    }
    ensure!(failed.is_empty(), "not updated: {}", failed.join(" "));
    Ok(())
}

/// Each tool is `name v1.2.3`, and below it its programs as `- name`.
fn of_uv(list: &str, folder: &Path) -> Vec<String> {
    let is_local = |name: &str| {
        let receipt = fs::read_to_string(folder.join(name).join("uv-receipt.toml"));
        let receipt = receipt.unwrap_or_default();
        // The options after the requirements can also name paths.
        let requirement = receipt
            .lines()
            .find(|line| line.contains(&format!("name = \"{name}\"")));
        let sources = ["editable =", "directory =", "path =", "git =", "url ="];
        requirement.is_some_and(|line| sources.iter().any(|source| line.contains(source)))
    };
    list.lines()
        .filter(|line| !line.starts_with('-'))
        .filter_map(|line| line.split_once(" v"))
        .map(|(name, _)| name.to_owned())
        .filter(|name| !is_local(name))
        .collect()
}

fn of_pnpm(json: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Folder {
        #[serde(default)]
        dependencies: BTreeMap<String, Dependency>,
    }
    #[derive(Deserialize)]
    struct Dependency {
        version: String,
    }
    let folders: Vec<Folder> = serde_json::from_str(json)?;
    let all = folders.into_iter().flat_map(|folder| folder.dependencies);
    // Local ones have a path there, and pnpm lists itself after it has updated itself.
    let names = all.filter(|(name, dependency)| {
        name != "pnpm" && dependency.version.starts_with(|c: char| c.is_ascii_digit())
    });
    Ok(names.map(|(name, _)| name).collect())
}

/// Each is `name v1.2.3:`, or `name v1.2.3 (source):` if it is not from crates.io.
fn of_cargo(list: &str) -> Vec<String> {
    list.lines()
        .filter(|line| !line.starts_with(' ') && !line.contains('('))
        .filter_map(|line| line.split_once(" v"))
        .map(|(name, _)| name.to_owned())
        .collect()
}

fn of_dotnet(json: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Answer {
        data: Vec<Package>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Package {
        package_id: String,
    }
    let answer: Answer = serde_json::from_str(json)?;
    let names = answer.data.into_iter().map(|package| package.package_id);
    Ok(names.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_names_the_manager() {
        assert_eq!(Tool::parse("uv:ruff"), Some((Tool::Uv, "ruff")));
        let angular = Some((Tool::Pnpm, "@angular/cli"));
        assert_eq!(Tool::parse("pnpm:@angular/cli"), angular);
        assert_eq!(Tool::parse("extra/niri"), None);
        assert_eq!(Tool::parse("uv:"), None);
    }

    #[test]
    fn local_ones_do_not_count() {
        let folder = tempfile::tempdir().unwrap();
        let receipt = |name: &str, text: &str| {
            fs::create_dir(folder.path().join(name)).unwrap();
            fs::write(folder.path().join(name).join("uv-receipt.toml"), text).unwrap();
        };
        receipt(
            "kb",
            "requirements = [{ name = \"kb\", editable = \"/kb\" }]",
        );
        receipt("ruff", "requirements = [{ name = \"ruff\" }]");
        let list = "kb v0.1.0\n- kb\nruff v0.17.6\n- ruff\n";
        assert_eq!(of_uv(list, folder.path()), ["ruff"]);

        let list = "mshell v0.1.0 (/mshell):\n    mshell\nrustlings v6.5.0:\n    rustlings\n";
        assert_eq!(of_cargo(list), ["rustlings"]);

        let json = r#"[{ "path": "/global", "dependencies": { "@angular/cli": { "version": "22.2.3" },
            "mine": { "version": "link:../mine" }, "pnpm": { "version": "12.18.0" } } }]"#;
        assert_eq!(of_pnpm(json).unwrap(), ["@angular/cli"]);
        assert!(of_pnpm(r#"[{ "path": "/global" }]"#).unwrap().is_empty());
        let json = r#"{ "version": 1, "data": [{ "packageId": "nswag.consolecore" }] }"#;
        assert_eq!(of_dotnet(json).unwrap(), ["nswag.consolecore"]);
    }
}
