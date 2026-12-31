# mshell: what is left

State of 2026-12-30. The reasons and the design are in [plan.md](plan.md); this is the short list of open work.

## Done

| Command                                  | Replaces                       | Key                  |
| ---------------------------------------- | ------------------------------ | -------------------- |
| `mshell snap <left\|right\|up\|down>`    | `SnapMoveMonitor.sh`           | `Mod+arrows`         |
| `mshell dropdown <terminal>`             | `Dropterminal.sh`              | `Mod+Shift+Return`   |
| `mshell lock [status]`                   | `Lock.sh`                      | `Mod+L`              |
| `mshell toggle touchpad`                 | `TouchPad.sh`                  | `XF86TouchpadToggle` |
| `mshell toggle game`                     | `GameMode.sh`                  | `Mod+Shift+G`        |
| `mshell kill`                            | `KillActiveProcess.sh`         | `Mod+Shift+Q`        |
| `mshell link`, `collect`                 | `link.sh`, `collect.sh`        |                      |
| `mshell install`, `update`, `remove`     | functions `i`, `u`, `r`        |                      |
| `mshell packages [sync]`                 | `packages/source.py`, decman   |                      |
| `mshell bootstrap`, `init`               |                                |                      |
| `mshell refresh`                         | `Refresh.sh`                   | `Mod+Alt+R`          |
| `mshell serve`, `bootstrap --from`       |                                |                      |
| `mshell keyboard`                        | the web app of Dark Project    |                      |
| `mshell check [--notify]`                |                                |                      |

- niri 26.12: the build for it passes the nested test with both 26.12 and 26.04.
- Dropdown focus: kitty used its activation token late and took the focus back, on 26.04 too. It no longer gets one.

## To try

### On pc995

- [x] `mshell toggle game` twice: the notifications, the power profile and the wallpaper must come back.
- [ ] The keys that now use Noctalia or niri, the media, volume and brightness keys also on the lock screen:

| Key                      | Now                                                                 |
| ------------------------ | ------------------------------------------------------------------- |
| Volume, mute, microphone | `noctalia msg volume-up`, `volume-down`, `volume-mute`, `mic-mute`  |
| Brightness               | `noctalia msg brightness-up`, `brightness-down`                     |
| Media                    | `noctalia msg media toggle`, `next`, `previous`, `stop`             |
| `Mod+A`                  | niri: `toggle-overview`                                             |
| Screenshots              | niri: `screenshot`, `screenshot-screen`, `screenshot-window`        |
| `Ctrl+Alt+W`             | `noctalia msg plugin martasskv5/wallpaper-select:daemon all random` |

The screenshots with a delay (`--in5`, `--in10`) have no direct replacement and still use `ScreenShot.sh`.

### On the laptop

The keys and the functions `i`, `u` and `r` call `~/.cargo/bin/mshell`, which the dotfiles do not bring along. Without
it they do nothing, **`Mod+L`** included.

- [ ] Run `install.sh` of the latest release there before pulling the dotfiles, and install `mlock`.
- [ ] `mshell toggle touchpad`; a nested niri has no touchpad.
- [ ] `mshell keyboard`: effects, colors, brightness, `off` and `on`, and whether the speed changes anything.
- [ ] The keyboard backlight keys: `noctalia msg keyboard-backlight-up`, `keyboard-backlight-down`.
- [ ] `mshell packages`, to see whether its list is still right. Its tools from uv, pnpm, cargo and dotnet are not listed yet.

## Then

- [ ] After the next release is installed on both devices, start `mshell check --notify` in `Startup_Apps.kdl`.
- [ ] Let the keyboard follow the theme, in the Noctalia plugins: [keyboard-theme.md](keyboard-theme.md).
- [ ] Try `mshell bootstrap` on a real new device. In a VM with a minimal Arch it works up to the desktop, login and lock
      included. Not tried: drivers of real graphics cards, and cloning over ssh.
- [ ] Decide about the packages marked as redundant: `mshell packages` lists them.
- [ ] Try `mshell update --tools` and `mshell install --force`; so far they ran only with programs that pretend.
- [ ] Delete the scripts that nothing uses any more, `Lock.sh` with `LockScreen.sh` and `RestoreExternalOutputs.sh`.

## Not in mshell

- **`PowerMangemant.sh`**: kills programs with `SIGKILL`. Noctalia has `power-set` and `power-cycle`.
- **`LockScreen.sh`, `RestoreExternalOutputs.sh`**: mlock covers all monitors.
- **`WallpaperAutoChange.sh`**: belongs in the `wallpaper-select` plugin, if it is still wanted.
- **`KeyboardLayout.sh`**: niri's `switch-layout "next"` is bound already.
- **Emoji, calculator, web search, wallpaper effects**: menus, so plugins of Noctalia or rofi.
