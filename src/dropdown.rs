//! One terminal that a key brings up and puts away again.
//!
//! niri has no hidden place for windows. Put away, the terminal waits on the last, otherwise empty
//! workspace.

use std::{path::Path, time::SystemTime};

use anyhow::{Context, Result, bail};
use niri_ipc::{Action, Window, Workspace, WorkspaceReferenceArg};

use crate::{niri::Niri, state};

/// Tells it from all other terminals.
const APP_ID: &str = "mshell.dropdown";
const STATE: &str = "dropdown";
/// A second key press while the terminal starts must not start another one.
const START_MILLIS: u128 = 3000;

pub fn run(command: &[&str]) -> Result<()> {
    let command = with_app_id(command)?;
    let mut niri = Niri::connect()?;
    if let Some(actions) = plan(&niri.windows()?, &niri.workspaces()?) {
        for action in actions {
            niri.act(action)?;
        }
        return Ok(());
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis();
    let started: Option<u128> = state::load(STATE);
    if started.is_some_and(|started| now.saturating_sub(started) < START_MILLIS) {
        return Ok(());
    }
    state::save(STATE, &now)?;
    // By niri, so that it outlives this program and gets the environment of the session.
    let command = without_token(command);
    niri.act(Action::Spawn { command })
}

/// niri gives each program a token with which it may take the focus. A new window has the focus anyway, but
/// kitty uses the token a moment later, and so came back into focus if it had been put away by then.
fn without_token(command: Vec<String>) -> Vec<String> {
    let env = [
        "env",
        "-u",
        "XDG_ACTIVATION_TOKEN",
        "-u",
        "DESKTOP_STARTUP_ID",
    ];
    env.map(str::to_owned).into_iter().chain(command).collect()
}

/// Adds the option that sets the app id.
fn with_app_id(command: &[&str]) -> Result<Vec<String>> {
    let (program, rest) = command.split_first().context("no terminal given")?;
    let options = match Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
    {
        _ if rest.iter().any(|arg| arg.contains(APP_ID)) => vec![],
        Some("kitty") => vec![format!("--class={APP_ID}")],
        Some("alacritty") => vec!["--class".into(), APP_ID.into()],
        Some("foot") => vec![format!("--app-id={APP_ID}")],
        Some("ghostty") => vec![
            format!("--class={APP_ID}"),
            "--gtk-single-instance=false".into(),
        ],
        _ => bail!("give `{program}` the option that sets its app id to {APP_ID}"),
    };
    let rest = rest.iter().map(|arg| (*arg).to_owned());
    Ok([(*program).to_owned()]
        .into_iter()
        .chain(options)
        .chain(rest)
        .collect())
}

/// Nothing if it does not run yet.
fn plan(windows: &[Window], workspaces: &[Workspace]) -> Option<Vec<Action>> {
    let terminal = windows
        .iter()
        .find(|window| window.app_id.as_deref() == Some(APP_ID))?;
    let id = terminal.id;
    let to = |workspace: &Workspace| Action::MoveWindowToWorkspace {
        window_id: Some(id),
        reference: WorkspaceReferenceArg::Id(workspace.id),
        focus: false,
    };
    let here = workspaces
        .iter()
        .find(|w| Some(w.id) == terminal.workspace_id);
    if terminal.is_focused {
        let last = workspaces
            .iter()
            .filter(|w| here.is_some_and(|here| w.output == here.output))
            .max_by_key(|w| w.idx);
        return Some(last.map(to).into_iter().collect());
    }
    let current = workspaces.iter().find(|w| w.is_focused);
    let is_here = here.is_some_and(|here| here.is_focused);
    let fetch = current.filter(|_| !is_here).map(to);
    Some(
        fetch
            .into_iter()
            .chain([Action::FocusWindow { id }])
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn window(id: u64, app_id: &str, workspace: u64, is_focused: bool) -> Window {
        let layout = json!({ "pos_in_scrolling_layout": null, "tile_size": [1.0, 1.0],
            "window_size": [1, 1], "tile_pos_in_workspace_view": null,
            "window_offset_in_tile": [0.0, 0.0] });
        serde_json::from_value(
            json!({ "id": id, "title": null, "app_id": app_id, "pid": null,
            "workspace_id": workspace, "is_focused": is_focused, "is_floating": true,
            "is_urgent": false, "layout": layout, "focus_timestamp": null }),
        )
        .unwrap()
    }

    /// Two on the first monitor and two on the second. Their id is ten times the monitor plus `idx`.
    fn workspaces(focused: u64) -> Vec<Workspace> {
        let workspace = |id: u64| {
            serde_json::from_value(json!({ "id": id, "idx": id % 10, "name": null,
                "output": format!("DP-{}", id / 10), "is_urgent": false, "is_active": id == focused,
                "is_focused": id == focused, "active_window_id": null }))
            .unwrap()
        };
        [11, 12, 21, 22].map(workspace).into()
    }

    fn moves_to(action: &Action) -> Option<u64> {
        match action {
            Action::MoveWindowToWorkspace {
                window_id: Some(7),
                reference: WorkspaceReferenceArg::Id(id),
                focus: false,
            } => Some(*id),
            _ => None,
        }
    }

    #[test]
    fn it_is_put_away_on_its_own_monitor() {
        let windows = [window(1, "kitty", 21, false), window(7, APP_ID, 21, true)];
        let actions = plan(&windows, &workspaces(21)).unwrap();
        assert_eq!(actions.iter().map(moves_to).collect::<Vec<_>>(), [Some(22)]);
    }

    #[test]
    fn it_comes_to_where_you_are() {
        let windows = [window(1, "kitty", 11, true), window(7, APP_ID, 22, false)];
        let actions = plan(&windows, &workspaces(11)).unwrap();
        assert_eq!(moves_to(&actions[0]), Some(11));
        assert!(matches!(actions[1..], [Action::FocusWindow { id: 7 }]));
        // Already there, below another window.
        let windows = [window(1, "kitty", 11, true), window(7, APP_ID, 11, false)];
        let actions = plan(&windows, &workspaces(11)).unwrap();
        assert!(matches!(actions[..], [Action::FocusWindow { id: 7 }]));
    }

    #[test]
    fn other_terminals_do_not_count() {
        assert!(plan(&[window(1, "kitty", 11, true)], &workspaces(11)).is_none());
    }

    #[test]
    fn the_terminal_gets_its_app_id() {
        let command = with_app_id(&["/usr/bin/kitty", "-e", "htop"]).unwrap();
        let class = "--class=mshell.dropdown";
        assert_eq!(command, ["/usr/bin/kitty", class, "-e", "htop"]);
        assert!(with_app_id(&["xterm"]).is_err());
        let own = ["st", "-c", "mshell.dropdown"];
        assert_eq!(with_app_id(&own).unwrap(), own);
        assert!(with_app_id(&[]).is_err());
    }
}
