# mshell

The parts of a [niri](https://github.com/niri-wm/niri) desktop that would otherwise be shell scripts, as one
small program for key bindings. No daemon. Needs niri 26.04.

```kdl
binds {
    Mod+Left  { spawn "mshell" "snap" "left"; }
    Mod+Right { spawn "mshell" "snap" "right"; }
    Mod+Up    { spawn "mshell" "snap" "up"; }
    Mod+Down  { spawn "mshell" "snap" "down"; }
    Mod+Shift+Return { spawn "mshell" "dropdown" "kitty"; }
    Mod+L     { spawn "mshell" "lock"; }
}
```

| Command | |
| --- | --- |
| `mshell snap left`, `right` | Gives the focused column half of the monitor. Pressed again, moves it to the next monitor |
| `mshell snap up`, `down` | Maximizes the column. Pressed again, moves it to the monitor or workspace there |
| `mshell dropdown <terminal> [args]` | Brings up a terminal of its own, or puts it away if it has the focus |
| `mshell lock` | Locks the screen with [mlock](https://github.com/martasskv5/mlock), or else hyprlock, and returns once it is locked |
| `mshell lock status` | Succeeds if it is locked |

The dropdown terminal can be kitty, Alacritty, foot or Ghostty (the last two are not tested). Its size and place come from a
window rule:

```kdl
window-rule {
    match app-id="^mshell\\.dropdown$"
    open-floating true
    default-column-width { proportion 0.65; }
    default-window-height { proportion 0.65; }
    default-floating-position x=0 y=60 relative-to="top"
}
```

niri cannot hide windows, so the terminal waits on the last workspace while it is put away.

Install it with `cargo install --path .`. What comes next is in [docs/plan.md](docs/plan.md).

`cargo test` checks the rules, and `scripts/nested-test.sh` tries them in an invisible niri; that needs weston
and jq.

License: GPL-3.0-or-later
