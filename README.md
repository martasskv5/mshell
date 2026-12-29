# mshell

The parts of a [niri](https://github.com/niri-wm/niri) desktop that would otherwise be shell scripts, as one
small program for key bindings. No daemon. Needs niri 26.04.

```kdl
binds {
    Mod+Left  { spawn "mshell" "snap" "left"; }
    Mod+Right { spawn "mshell" "snap" "right"; }
    Mod+Up    { spawn "mshell" "snap" "up"; }
    Mod+Down  { spawn "mshell" "snap" "down"; }
}
```

| Command | |
| --- | --- |
| `mshell snap left`, `right` | Gives the focused column half of the monitor. Pressed again, moves it to the next monitor |
| `mshell snap up`, `down` | Maximizes the column. Pressed again, moves it to the monitor or workspace there |

Install it with `cargo install --path .`. What comes next is in [docs/plan.md](docs/plan.md).

`cargo test` checks the rules, and `scripts/nested-test.sh` tries them in an invisible niri; that needs weston
and jq.

License: GPL-3.0-or-later
