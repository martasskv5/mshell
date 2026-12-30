//! Arranges the focused column the way Windows does with its arrow keys.

use std::str::FromStr;

use anyhow::{Error, Result, bail};
use niri_ipc::{Action, LogicalOutput, SizeChange};
use serde::{Deserialize, Serialize};

use crate::{niri::Niri, state};

const STATE: &str = "snap";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl FromStr for Direction {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        Ok(match text {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            _ => bail!("`{text}` is not left, right, up or down"),
        })
    }
}

/// A window that was snapped to a side, and where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Snapped {
    window: u64,
    direction: Direction,
    output: String,
    output_width: u32,
}

/// What is focused.
struct Focus {
    window: u64,
    width: i32,
    output: String,
    area: LogicalOutput,
}

impl Focus {
    fn share(&self) -> f64 {
        f64::from(self.width) / f64::from(self.area.width.max(1))
    }

    /// With room for gaps and borders.
    fn is_maximized(&self) -> bool {
        self.share() >= 0.85
    }

    fn is_half(&self) -> bool {
        (0.3..=0.7).contains(&self.share())
    }
}

pub fn run(direction: Direction) -> Result<()> {
    let mut niri = Niri::connect()?;
    let (Some(window), Some(output)) = (niri.focused_window()?, niri.focused_output()?) else {
        return Ok(());
    };
    let Some(area) = output.logical else {
        return Ok(());
    };
    let focus = Focus {
        window: window.id,
        width: window.layout.window_size.0,
        output: output.name,
        area,
    };
    let others: Vec<_> = niri
        .outputs()?
        .into_iter()
        .filter(|(name, _)| *name != focus.output)
        .filter_map(|(_, output)| output.logical)
        .collect();
    let (actions, snapped) = plan(direction, &focus, &others, state::load(STATE).as_ref());
    // First, because the next key press may already be on its way.
    state::save(STATE, &snapped)?;
    for action in actions {
        niri.act(action)?;
    }
    Ok(())
}

/// Returns what to do, and what to remember. `last` is that of the last time.
fn plan(
    direction: Direction,
    focus: &Focus,
    others: &[LogicalOutput],
    last: Option<&Snapped>,
) -> (Vec<Action>, Option<Snapped>) {
    let has_monitor = others.iter().any(|o| lies(o, direction, &focus.area));
    if matches!(direction, Direction::Up | Direction::Down) {
        let action = if !focus.is_maximized() {
            Action::MaximizeColumn {}
        } else if has_monitor {
            to_monitor(direction)
        } else if direction == Direction::Up {
            Action::MoveColumnToWorkspaceUp { focus: true }
        } else {
            Action::MoveColumnToWorkspaceDown { focus: true }
        };
        return (vec![action], None);
    }

    let snapped = Snapped {
        window: focus.window,
        direction,
        output: focus.output.clone(),
        output_width: focus.area.width,
    };
    // Only if it still looks as it was left: it may have been resized or moved since.
    if has_monitor && last == Some(&snapped) && focus.is_half() {
        // Forgotten, so that the next press snaps it to the side over there.
        return (vec![to_monitor(direction)], None);
    }
    let mut actions = Vec::new();
    if focus.is_maximized() {
        // Toggles.
        actions.push(Action::MaximizeColumn {});
    }
    actions.push(Action::SetColumnWidth {
        change: SizeChange::SetProportion(50.0),
    });
    actions.push(if direction == Direction::Left {
        Action::MoveColumnLeft { focus: true }
    } else {
        Action::MoveColumnRight { focus: true }
    });
    (actions, Some(snapped))
}

fn to_monitor(direction: Direction) -> Action {
    match direction {
        Direction::Left => Action::MoveColumnToMonitorLeft {},
        Direction::Right => Action::MoveColumnToMonitorRight {},
        Direction::Up => Action::MoveColumnToMonitorUp {},
        Direction::Down => Action::MoveColumnToMonitorDown {},
    }
}

/// Whether `other` lies in that direction, next to `area` and not only diagonally.
fn lies(other: &LogicalOutput, direction: Direction, area: &LogicalOutput) -> bool {
    let overlaps = |a: i32, a_size: u32, b: i32, b_size: u32| {
        i64::from(a) < i64::from(b) + i64::from(b_size)
            && i64::from(b) < i64::from(a) + i64::from(a_size)
    };
    let is_beside = overlaps(other.y, other.height, area.y, area.height);
    let is_above_or_below = overlaps(other.x, other.width, area.x, area.width);
    match direction {
        Direction::Left => other.x < area.x && is_beside,
        Direction::Right => other.x > area.x && is_beside,
        Direction::Up => other.y < area.y && is_above_or_below,
        Direction::Down => other.y > area.y && is_above_or_below,
    }
}

#[cfg(test)]
mod tests {
    use Direction::*;
    use niri_ipc::Transform;

    use super::*;

    fn area(x: i32, y: i32) -> LogicalOutput {
        LogicalOutput {
            x,
            y,
            width: 1920,
            height: 1080,
            scale: 1.0,
            transform: Transform::Normal,
        }
    }

    /// The right one of two monitors.
    fn focus(width: i32) -> Focus {
        Focus {
            window: 7,
            width,
            output: "DP-1".into(),
            area: area(1920, 0),
        }
    }

    fn names(actions: &[Action]) -> Vec<String> {
        let name = |action| {
            let text = format!("{action:?}");
            text.split([' ', '{']).next().unwrap().to_owned()
        };
        actions.iter().map(name).collect()
    }

    #[test]
    fn a_second_press_moves_to_the_next_monitor() {
        let others = [area(0, 0)];
        let (actions, last) = plan(Left, &focus(1200), &others, None);
        assert_eq!(names(&actions), ["SetColumnWidth", "MoveColumnLeft"]);
        let (actions, after) = plan(Left, &focus(950), &others, last.as_ref());
        assert_eq!(names(&actions), ["MoveColumnToMonitorLeft"]);
        assert_eq!(after, None);

        // Not if anything is different by then.
        let snaps = |direction, focus: &Focus, others: &[LogicalOutput]| {
            let actions = plan(direction, focus, others, last.as_ref()).0;
            names(&actions).contains(&"SetColumnWidth".to_owned())
        };
        assert!(snaps(Right, &focus(950), &others));
        assert!(snaps(Left, &focus(1900), &others));
        assert!(snaps(Left, &focus(400), &others));
        assert!(snaps(Left, &focus(950), &[]));
        for change in [
            |f: &mut Focus| f.window = 8,
            |f: &mut Focus| f.output = "DP-2".into(),
            |f: &mut Focus| f.area.width = 1800,
        ] {
            let mut changed = focus(950);
            change(&mut changed);
            assert!(snaps(Left, &changed, &others));
        }
    }

    #[test]
    fn a_maximized_column_is_restored_before_it_is_snapped() {
        let actions = plan(Right, &focus(1912), &[], None).0;
        let expected = ["MaximizeColumn", "SetColumnWidth", "MoveColumnRight"];
        assert_eq!(names(&actions), expected);
    }

    #[test]
    fn up_and_down_maximize_and_then_move() {
        let below = [area(1920, 1080)];
        let act = |direction, width, others: &[LogicalOutput]| {
            let (actions, last) = plan(direction, &focus(width), others, None);
            assert_eq!(last, None);
            names(&actions).join(" ")
        };
        assert_eq!(act(Up, 950, &below), "MaximizeColumn");
        assert_eq!(act(Down, 1912, &below), "MoveColumnToMonitorDown");
        assert_eq!(act(Up, 1912, &below), "MoveColumnToWorkspaceUp");
        assert_eq!(act(Down, 1912, &[]), "MoveColumnToWorkspaceDown");
    }

    #[test]
    fn monitors_that_touch_only_at_a_corner_do_not_count() {
        let here = area(0, 0);
        assert!(lies(&area(1920, 500), Right, &here));
        assert!(!lies(&area(1920, 1080), Right, &here));
        assert!(!lies(&area(1920, 1080), Down, &here));
        assert!(!lies(&area(1920, 0), Left, &here));
        assert!(lies(&area(-100, -1080), Up, &here));
    }

    #[test]
    fn only_known_directions_are_accepted() {
        assert_eq!("up".parse::<Direction>().unwrap(), Up);
        assert!("Up".parse::<Direction>().is_err());
    }
}
