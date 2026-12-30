# mshell: plan

One small Rust program that replaces the shell scripts niri relies on. Based on `migration-audit/` in the
dotfiles repo (79 scripts, 2026-12-29), checked again on the same day against the running system: niri
26.04, Noctalia 5.8.0.

## The short version

Most scripts do not need a Rust version. Noctalia and niri already do their job, so a changed line in
`Keybinds.kdl` is enough. What is left for `mshell` is what neither can do:

| Command | Replaces | Bound to |
| --- | --- | --- |
| `mshell snap <left\|right\|up\|down>` | `SnapMoveMonitor.sh` | `Mod+arrows` |
| `mshell dropdown <command>` | `Dropterminal.sh` | `Mod+Shift+Return` |
| `mshell lock [status]` | `Lock.sh`, `LockScreen.sh`, `RestoreExternalOutputs.sh` | `Mod+L`, swayidle |
| `mshell toggle <game\|touchpad>` | `GameMode.sh`, `TouchPad.sh` | `Mod+Shift+G`, `XF86TouchpadToggle` |
| `mshell kill` | `KillActiveProcess.sh` | `Mod+Shift+Q` |

## Answers to what the audit left open

- **Noctalia commands exist** for volume, microphone, brightness, keyboard backlight, media, night light,
  theme mode, Wi-Fi, screenshots, power profiles, keyboard layout and the session menu. See the table below.
- **`niri msg -j outputs` is an object** with the output names as keys. So the wallpaper scripts that
  use `.[0].name` or `is_focused` really are broken, as the audit suspected.
- **`Dropterminal.sh` is no dropdown on niri.** It opens a new terminal each time and leaves. The 380 lines
  after that are for Hyprland.
- **`GameMode.sh` only stops the wallpaper daemon.** Animations stay on.
- **`TouchPad.sh` does nothing on niri**, except for the notification.

## Step 1: no code, only key bindings

Each line can be tried alone. Commands were taken from `noctalia msg --help`; what they do on screen still
has to be tried. Do `volume` first, as it is the easiest to check.

| Script | Instead |
| --- | --- |
| `Volume.sh --inc / --dec` | `noctalia msg volume-up` / `volume-down` |
| `Volume.sh --toggle / --toggle-mic` | `noctalia msg volume-mute` / `mic-mute` |
| `Brightness.sh --inc / --dec` | `noctalia msg brightness-up` / `brightness-down` |
| `BrightnessKbd.sh --inc / --dec` | `noctalia msg keyboard-backlight-up` / `keyboard-backlight-down` |
| `MediaCtrl.sh` | `noctalia msg media toggle` / `next` / `previous` / `stop` |
| `Hyprsunset.sh toggle` | `noctalia msg nightlight-force-toggle` |
| `DarkLight.sh` | `noctalia msg theme-mode-toggle` |
| `AirplaneMode.sh` | `noctalia msg wifi-toggle` |
| `KeyboardLayout.sh switch` | niri's `switch-layout "next"` |
| `OverviewToggle.sh` | niri's `toggle-overview` |
| `ScreenShot.sh --now / --area / --active` | niri's `screenshot-screen`, `screenshot`, `screenshot-window` |
| `WallpaperRandom.sh` | `noctalia msg plugin martasskv5/wallpaper-select:daemon all random` |
| `ChangeBlur.sh`, `KeybindsLayoutInit.sh` | nothing; both do nothing today |

Two things to know:

- **Night light:** `Startup_Apps.kdl` starts both `Hyprsunset.sh` and `wlsunset`. If Noctalia takes over,
  both lines have to go, or they fight over the colours.
- **While locked:** the volume, media and brightness keys have `allow-when-locked=true`. Keep that, and try
  them on the lockscreen.

## Step 2: `mshell`

### How it is built

- One binary, no daemon. Each key press starts it, it asks niri, acts and ends.
- [`niri-ipc`](https://crates.io/crates/niri-ipc) talks to niri over its socket, without `niri msg` and `jq`.
  Its version follows niri's: it is `=26.12.0`, which also works with niri 26.04.
- State belongs in `$XDG_RUNTIME_DIR/mshell/`, so that it is gone after a logout. Nothing in `/tmp`.
- Errors become a notification, because nobody sees the output of a key binding.
- GPL-3.0-or-later, like mlock and the dotfiles. Port by behaviour, not line by line.
- The rules (where to snap, what comes next) are plain functions on niri's data and get tests. Only a
  thin layer sends the actions. A nested niri inside an invisible weston tests that layer, as mlock's
  `scripts/nested-test.sh` does.

Nothing has to be shared with mlock. `mshell lock` runs `mlock --lock --daemonize`, which returns once the
screen is locked.

### In this order

1. **`snap`**, done. Used most, and already pure niri logic. The script runs about eight programs and sleeps 30 to 50 ms
   in between; `mshell` uses one connection, and takes 32 instead of 85 ms per key press. Rules to keep: the first press snaps to half the
   width, the same direction again moves to the next monitor, up and down maximise first and then move to
   the monitor or workspace there.
2. **`dropdown`**, done. New behaviour: one floating terminal, found by its app id. Hidden: bring it to the
   current workspace and focus it. Focused: move it away to the last workspace. Not running: start it.
   Size and position come from a window rule in KDL.
3. **`lock`**, done. `Lock.sh` as it is, but it always asks the compositor instead of trusting the list of processes, including hyprlock as the fallback. swayidle depends on the promise that
   it returns only once the screen is locked, so test sleep and wake before switching over.
4. **`toggle`**, done. niri has no command for this, but it reloads its configuration within about half a second
   when a file changes. So `mshell` rewrites a small file that `config.kdl` includes last:
   `include optional=true "~/.local/state/mshell/toggle.kdl"`. Tried in a nested niri 26.04:
   - `animations { off; }` turns them off and an empty file brings everything back, with the durations.
   - `optional=true` is a must: without it and without the file, niri ignores the whole configuration.
   - `touchpad { off; }` replaces the whole touchpad section, by the documentation. Harmless while it is off,
     but not seen in action, because a nested niri has no touchpad.
   - Write a new file and rename it over the old one, so that niri never reads half of it.
5. **`kill`**, done. It refuses X11 windows, because niri only knows the process of all of them. The end of the list, because `Mod+Q` already closes windows properly.

6. **`link`, `collect`, `install`, `update`, `remove`, `packages`**, done. These came from `link.sh`, `collect.sh`,
   `packages/source.py` (for decman) and the shell functions `i`, `u` and `r` of the dotfiles. The dotfiles keep only
   data: `mshell.json` and `packages/*.txt`.
7. **`bootstrap`, `init`**, done. A fresh Arch becomes this desktop, or a desktop becomes new dotfiles. All questions come
   first. A step that fails is noted and the next one goes on, because a half finished desktop with a list of what
   is missing is worth more than an error; it can run again.

## Step 3: menus

These stay outside `mshell`: they are panels, so they belong in `noctalia-plugins`.

- **Try first whether Noctalia has it:** clipboard (`ClipManager.sh`), emoji (`RofiEmoji.sh`), calculator
  (`RofiCalc.sh`) and web search (`RofiSearch.sh`). `panel-toggle` mentions the launcher with `/emo`.
- **New plugins, if still wanted:** wallpaper effects, theme picker (one instead of three), mlock theme.
- **Last:** `Kool_Quick_Settings.sh`, since it only opens the others.

## Not to be ported

- `PowerMangemant.sh`: it kills programs on the graphics card with `SIGKILL`. Noctalia has `power-set` and
  `power-cycle`.
- `UserConfigsSwitcher.sh`: runs `rm -rf` in the niri configuration, and nothing uses it.
- Everything in `04-legacy-hyprland-waybar/`, except that `Hypridle.sh` still starts swayidle. Replace it with
  `spawn-at-startup "swayidle" "-w" "-C" "..."` before deleting that folder's scripts.

## Decisions for you

1. **Several monitors while locked:** `LockScreen.sh` turned the other monitors off. mlock covers all of them,
   and `Mod+L` has not used that script since. Suggestion: drop it, and `RestoreExternalOutputs.sh` with it.
2. **Game mode:** what should it do? Suggestion: no animations, no notifications
   (`notification-dnd-set`), the performance profile, and no wallpaper daemon. Built like this.
3. **Dropdown terminal:** kitty, as bound today, or Ghostty?
4. **Weather scripts:** only `LockScreen.sh` still uses them. Suggestion: drop them together.
5. **Where it lives:** its own public repository, or a folder in the dotfiles? Suggestion: its own, because
   that allows releases and a package as with mlock.
