//! The lists of packages that devices should have.
//!
//! `packages/shared.txt` in the dotfiles is for all devices, `packages/<host>.txt` for one. A package is in
//! the shared list or in those of devices, not in both. A line `## Name` starts a category; in it the packages
//! are sorted by name.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::PathBuf,
};

use anyhow::{Context, Result, bail};

use crate::{dotfiles::Dotfiles, state};

const SHARED: &str = "shared";
/// For new packages without a category, in a list that has some.
const UNSORTED: &str = "Unsorted";

/// The lines of each list, by the name of its device or `shared`. Comments stay as they are.
pub struct Lists {
    folder: PathBuf,
    host: String,
    lists: BTreeMap<String, Vec<String>>,
    /// As they are on the disk.
    saved: BTreeMap<String, Vec<String>>,
}

fn package_of(line: &str) -> &str {
    line.split('#').next().unwrap_or_default().trim()
}

fn heading_of(line: &str) -> Option<&str> {
    line.strip_prefix("## ").map(str::trim)
}

/// Each package with its category, which is empty for those above the first one.
fn entries(lines: &[String]) -> BTreeMap<&str, &str> {
    let mut category = "";
    let mut entries = BTreeMap::new();
    for line in lines {
        if let Some(heading) = heading_of(line) {
            category = heading;
        } else if !package_of(line).is_empty() {
            entries.insert(package_of(line), category);
        }
    }
    entries
}

impl Lists {
    pub fn load(dotfiles: &Dotfiles) -> Result<Self> {
        let folder = dotfiles.root.join("packages");
        let mut lists = BTreeMap::from([(SHARED.to_owned(), vec![])]);
        lists.insert(dotfiles.host.clone(), vec![]);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error).with_context(|| folder.display().to_string()),
        };
        for entry in entries.into_iter().flatten() {
            let path = entry?.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if let Some(name) = name.strip_suffix(".txt") {
                let text = fs::read_to_string(&path).with_context(|| path.display().to_string())?;
                lists.insert(name.to_owned(), text.lines().map(str::to_owned).collect());
            }
        }
        Ok(Self {
            folder,
            host: dotfiles.host.clone(),
            saved: lists.clone(),
            lists,
        })
    }

    /// The category that starts like this. New ones are made by writing them in a list.
    pub fn category(&self, start: &str) -> Result<String> {
        let lines = self.lists.values().flatten();
        let all: BTreeSet<_> = lines.filter_map(|line| heading_of(line)).collect();
        let start = start.to_lowercase();
        let exact = all.iter().find(|name| name.to_lowercase() == start);
        let mut similar = all
            .iter()
            .filter(|name| name.to_lowercase().starts_with(&start));
        match (exact, similar.next(), similar.next()) {
            (Some(name), ..) | (None, Some(name), None) => Ok((*name).to_owned()),
            _ => bail!(
                "`{start}` is not one category, there are: {}",
                all.into_iter().collect::<Vec<_>>().join(", ")
            ),
        }
    }

    fn category_in(&self, list: &str, package: &str) -> Option<&str> {
        entries(self.lists.get(list)?).get(package).copied()
    }

    fn has(&self, list: &str, package: &str) -> bool {
        self.category_in(list, package).is_some()
    }

    /// Where any of the lists has it.
    fn known_category(&self, package: &str) -> Option<String> {
        let mut found = self
            .lists
            .keys()
            .filter_map(|list| self.category_in(list, package));
        found.find(|name| !name.is_empty()).map(str::to_owned)
    }

    /// What this device should have.
    pub fn wanted(&self) -> BTreeSet<String> {
        [SHARED, &self.host]
            .iter()
            .filter_map(|list| self.lists.get(*list))
            .flat_map(|lines| entries(lines).into_keys())
            .map(str::to_owned)
            .collect()
    }

    fn insert(&mut self, list: &str, package: &str, category: Option<&str>) {
        if self.has(list, package) {
            return;
        }
        let lines = self.lists.entry(list.to_owned()).or_default();
        let is_heading = |line: &String| heading_of(line).is_some();
        let fallback = lines.iter().any(is_heading).then_some(UNSORTED);
        let start = match category.or(fallback) {
            None => 0,
            Some(name) => {
                let found = lines.iter().position(|line| heading_of(line) == Some(name));
                found.map_or_else(
                    || {
                        if lines.last().is_some_and(|line| !line.is_empty()) {
                            lines.push(String::new());
                        }
                        lines.push(format!("## {name}"));
                        lines.len()
                    },
                    |at| at + 1,
                )
            }
        };
        let rest = &lines[start..];
        let mut end = rest.iter().position(is_heading).unwrap_or(rest.len());
        while end > 0 && rest[end - 1].is_empty() {
            end -= 1;
        }
        let at = rest[..end]
            .iter()
            .position(|line| package_of(line) > package);
        lines.insert(start + at.unwrap_or(end), package.to_owned());
    }

    fn drop_from(&mut self, list: &str, package: &str) {
        if let Some(lines) = self.lists.get_mut(list) {
            lines.retain(|line| package_of(line) != package);
        }
    }

    fn devices(&self) -> Vec<String> {
        let names = self.lists.keys().filter(|name| *name != SHARED);
        names.cloned().collect()
    }

    /// Without a category it stays in the one it has.
    pub fn add(&mut self, packages: &[String], shared: bool, category: Option<&str>) {
        for package in packages {
            let list = if shared || self.has(SHARED, package) {
                SHARED.to_owned()
            } else {
                self.host.clone()
            };
            if category.is_some() && self.category_in(&list, package) != category {
                self.drop_from(&list, package);
            }
            let known = self.known_category(package);
            self.insert(&list, package, category.or(known.as_deref()));
            if shared {
                for device in self.devices() {
                    self.drop_from(&device, package);
                }
            }
        }
    }

    /// The other devices keep a shared package, each in its own list.
    pub fn remove_here(&mut self, packages: &BTreeSet<String>) {
        for package in packages {
            if self.has(SHARED, package) {
                let category = self.known_category(package);
                self.drop_from(SHARED, package);
                for device in self.devices() {
                    self.insert(&device, package, category.as_deref());
                }
            }
            self.drop_from(&self.host.clone(), package);
        }
    }

    pub fn remove_everywhere(&mut self, packages: &BTreeSet<String>) {
        for package in packages {
            for list in self.lists.keys().cloned().collect::<Vec<_>>() {
                self.drop_from(&list, package);
            }
        }
    }

    /// Tells what changed.
    pub fn save(&mut self) -> Result<()> {
        for (name, lines) in &self.lists {
            let old = self.saved.get(name).map_or(&[][..], Vec::as_slice);
            if lines == old {
                continue;
            }
            fs::create_dir_all(&self.folder)?;
            let path = self.folder.join(format!("{name}.txt"));
            let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
            state::replace(&path, text.as_bytes())?;
            let (old, new) = (entries(old), entries(lines));
            let added = new
                .iter()
                .filter(|(p, category)| old.get(*p) != Some(category));
            let added = added.map(|(package, category)| match *category {
                "" => format!("+{package}"),
                category => format!("+{package} ({category})"),
            });
            let removed = old.keys().filter(|package| !new.contains_key(*package));
            let changes: Vec<_> = added
                .chain(removed.map(|package| format!("-{package}")))
                .collect();
            println!("packages/{name}.txt: {}", changes.join(" "));
        }
        self.saved = self.lists.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lists(shared: &[&str], here: &[&str], there: &[&str]) -> Lists {
        let lines = |lines: &[&str]| lines.iter().map(|line| (*line).to_owned()).collect();
        let lists = BTreeMap::from([
            (SHARED.to_owned(), lines(shared)),
            ("here".to_owned(), lines(here)),
            ("there".to_owned(), lines(there)),
        ]);
        Lists {
            folder: PathBuf::new(),
            host: "here".into(),
            saved: lists.clone(),
            lists,
        }
    }

    fn all(lists: &Lists) -> [String; 3] {
        [SHARED, "here", "there"].map(|name| lists.lists[name].join(" "))
    }

    #[test]
    fn a_new_package_belongs_to_this_device() {
        let mut lists = lists(&["bat"], &["# mine", "zed"], &[]);
        lists.add(&["bat".into(), "niri".into(), "niri".into()], false, None);
        assert_eq!(all(&lists), ["bat", "# mine niri zed", ""]);
    }

    #[test]
    fn a_shared_package_leaves_the_other_lists() {
        let mut lists = lists(&["bat"], &["niri", "zed"], &["niri # laptop"]);
        lists.add(&["niri".into()], true, None);
        assert_eq!(all(&lists), ["bat niri", "zed", ""]);
    }

    #[test]
    fn other_devices_keep_what_is_removed_here() {
        let mut lists = lists(&["bat", "niri"], &["zed"], &["vim"]);
        lists.remove_here(&["bat".to_owned(), "zed".to_owned()].into());
        assert_eq!(all(&lists), ["niri", "", "bat vim"]);
        lists.remove_everywhere(&["niri".to_owned(), "vim".to_owned()].into());
        assert_eq!(all(&lists), ["", "", "bat"]);
    }

    #[test]
    fn a_package_goes_into_its_category() {
        let here = ["## CLI", "bat", "yq", "", "## Apps", "gimp"];
        let mut lists = lists(&["## Fonts"], &here, &["## Apps", "zed"]);
        lists.add(&["eza".into()], false, Some("CLI"));
        // Another device knows where it belongs.
        lists.add(&["zed".into()], false, None);
        lists.add(&["new".into()], false, None);
        let expected = "## CLI bat eza yq  ## Apps gimp zed  ## Unsorted new";
        assert_eq!(all(&lists)[1], expected);
        // It can move, and does not without a reason.
        lists.add(&["new".into()], false, Some("CLI"));
        lists.add(&["new".into()], false, None);
        let expected = "## CLI bat eza new yq  ## Apps gimp zed  ## Unsorted";
        assert_eq!(all(&lists)[1], expected);
        lists.add(&["gimp".into()], true, None);
        assert_eq!(all(&lists)[0], "## Fonts  ## Apps gimp");
    }

    #[test]
    fn the_start_of_a_category_is_enough() {
        let lists = lists(&["## CLI tools", "## Desktop"], &["## Desktop apps"], &[]);
        assert_eq!(lists.category("cli").unwrap(), "CLI tools");
        assert_eq!(lists.category("desktop").unwrap(), "Desktop");
        assert!(lists.category("de").is_err());
        assert!(lists.category("x").is_err());
    }
}
