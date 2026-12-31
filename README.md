# mshell

The parts of a [niri](https://github.com/niri-wm/niri) desktop that would otherwise be shell scripts, as one
small program for key bindings, and for the dotfiles and packages behind it. No daemon. Made for niri 26.12, and also
works with 26.04.

```kdl
binds {
    Mod+Left  { spawn "mshell" "snap" "left"; }
    Mod+Right { spawn "mshell" "snap" "right"; }
    Mod+Up    { spawn "mshell" "snap" "up"; }
    Mod+Down  { spawn "mshell" "snap" "down"; }
    Mod+Shift+Return { spawn "mshell" "dropdown" "kitty"; }
    Mod+L     { spawn "mshell" "lock"; }
    Mod+Shift+G { spawn "mshell" "toggle" "game"; }
    XF86TouchpadToggle { spawn "mshell" "toggle" "touchpad"; }
    Mod+Shift+Q { spawn "mshell" "kill"; }
    Mod+Alt+R { spawn "mshell" "refresh"; }
}
```

| Command | |
| --- | --- |
| `mshell snap left`, `right` | Gives the focused column half of the monitor. Pressed again, moves it to the next monitor |
| `mshell snap up`, `down` | Maximizes the column. Pressed again, moves it to the monitor or workspace there |
| `mshell dropdown <terminal> [args]` | Brings up a terminal of its own, or puts it away if it has the focus |
| `mshell lock` | Locks the screen with [mlock](https://github.com/martasskv5/mlock), or else hyprlock, and returns once it is locked |
| `mshell lock status` | Succeeds if it is locked |
| `mshell toggle touchpad` | Switches the touchpad off, or on again |
| `mshell toggle game` | Game mode: no animations, notifications or wallpaper daemon, and the performance profile. Pressed again, brings back what was before |
| `mshell kill` | Ends the program of the focused window |
| `mshell refresh` | Restarts Noctalia, for when it did not come up or hangs, and starts kanshi and awww-daemon if they are gone |
| `mshell keyboard` | Shows or changes the light of a Dark Project ALU87A keyboard or an ASUS laptop, see [below](#keyboard) |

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

`toggle` writes to a small file, which `config.kdl` has to include as its last line:

```kdl
include optional=true "~/.local/state/mshell/toggle.kdl"
```

Game mode uses Noctalia, power-profiles-daemon and awww, and leaves out what is missing.

## Speed

Compared with the shell scripts that it replaced, on a desktop PC with niri 26.12. The median time:

| | Script | mshell | |
| --- | ---: | ---: | --- |
| `snap left`, `right` | 70.6 ms | 19.3 ms | 3.7 times as fast |
| `snap up`, `down` | 87.3 ms | 35.9 ms | 2.4 times |
| `lock status` | 4.0 ms | 1.1 ms | 3.7 times |
| `kill` | 33.4 ms | 32.9 ms | the same |
| `link` | 43.2 ms | 2.6 ms | 16 times |
| `collect` | 40.9 ms | 12.2 ms | 3.4 times |
| `install`, 4 packages that are there already | 924 ms | 340 ms | 2.7 times |
| `refresh`, until Noctalia answers | 326 ms | 346 ms | the same |
| `refresh` if Noctalia hangs | never worked | 3.4 s | |

For one `snap` the script started 34 processes and used 55 ms of processor time; mshell is one process and uses less
than 1 ms. The rest of the time it waits for niri. Each was run 8 to 40 times in an invisible niri with one monitor,
`refresh` with a hanging Noctalia 4 times. For `install`, sudo only pretended, so nothing was installed.

## Keyboard

For the light of the Dark Project ALU87A (Midnight, ANSI, `342d:e40f`) and of ASUS laptops, ROG and TUF. If both are
there, the ALU87A.

```sh
mshell keyboard                            # what it does now
mshell keyboard solid ff8800
mshell keyboard wave rainbow --speed 4
mshell keyboard blue --brightness 2        # the effect stays
mshell keyboard off                        # and on
mshell keyboard pause                      # and resume, with the brightness from before
```

| Effects | |
| --- | --- |
| Both | `solid`, `breathing`, `wave`, `cycle`, `star`, `rain`, `ripples` |
| ALU87A | `spiral`, `random`, `river`, `sine`, and when you type `trigger`, `discharge` and `footprint`: all is lit, and pressed keys go dark for a moment |
| ASUS | `pulse`, `highlight`, `laser`, `comet`, `flash`. Each model has only some; the error for a wrong one names them |

What is not named stays as it is. Effects that are always in all colors, like `cycle`, change to `solid` if you name
only a color. The brightness goes from 0 to 4 and the speed from 1 to 5. `on` after `off` is full brightness.
`pause` is for when the monitors go off, as in the configuration of swayidle:

```
timeout 330 'niri msg action power-off-monitors; mshell keyboard pause' resume 'mshell keyboard resume'
```

**ALU87A:** it keeps all of it in the profile that is in use, also without mshell. Others by Dark Project speak another
protocol. It needs access to the keyboard, by `/etc/udev/rules.d/70-darkproject.rules`. Plug it in again after that:

```
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="342d", ATTRS{idProduct}=="e40f", TAG+="uaccess"
```

**ASUS:** it needs [asusctl](https://asus-linux.org) with its service `asusd`. There are only three levels of
brightness and speed, so mshell takes the nearest. TUF laptops have no direction, and with asusctl 6.5.0 their speed
probably stays the same: it sends numbers that the driver does not know. Not tried on a real one yet.

## Dotfiles

They are in `~/dotfiles`, or where `MSHELL_DOTFILES` points to.

| Command | |
| --- | --- |
| `mshell link` | Links `shared/*` and `hosts/<hostname>/apps/*` into `~/.config`, the systemd units, and `home/.*` into the home folder. What is in the way is kept as `*.bak.<time>` |
| `mshell collect` | Shows what `~/.config` has and the dotfiles do not. `mshell collect go` copies it |

`mshell.json` in the dotfiles sets what `collect` does:

```json
{
  "main_host": "desktop",
  "merge_by_hand": ["niri"],
  "collect_skip": ["discord", "*chrom*"]
}
```

From the main host it copies to `shared`, from others to `hosts/<hostname>/apps`.

## Updates

`mshell check` tells whether there is a newer release of mshell, and which files `git pull` would bring to the dotfiles.
It only names those for this device: `shared`, `home`, `mshell.json`, `hosts/<hostname>`, and the package lists of all
devices and of this one. It changes none of them.

It asks over https, also if the remote is one for ssh, so a public repository needs no key. A private one needs a key in
the agent; it never asks for a passphrase.

With `--notify` it shows a notification, and only if there is something new. If there is no network yet, it tries for
about five minutes. For a check after each login:

```kdl
spawn-sh-at-startup "sleep 60; exec $HOME/.cargo/bin/mshell check --notify"
```

## A new device

On a fresh Arch, also a minimal one, as a user who may use sudo:

```sh
curl -fsSLO https://github.com/martasskv5/mshell/releases/latest/download/install.sh
sh install.sh
~/.cargo/bin/mshell bootstrap
```

`bootstrap` gets the dotfiles over ssh, or over https if there is no key, or from the repository you name:
`mshell bootstrap <owner>/<name>` or any address. Then it asks what it needs to know, and works alone after that:

1. The CachyOS repositories, if you want them, with their official script. Some packages are only there.
2. The shared packages, in the categories you choose, and those of this device. What cannot be installed is skipped and
   named at the end.
3. The repositories in `clone`, the links, and [mlock](https://github.com/martasskv5/mlock) from its latest release as
   the login screen. Without a Vulkan driver the login screen stays as it was.
4. The services in `services` and `user_services`, and zsh as the shell if the dotfiles have a `.zshrc`.

If another device already has the packages, start `mshell serve` there and add what it says to the command here:
`mshell bootstrap --from 192.168.1.10:8000/<code>`. pacman then asks it first for each package, and the mirrors for the
rest. It offers the cache of pacman, and what yay has built there, so nothing from the AUR is built again. Signatures are
checked as always; the code stands for the checksums of the packages from the AUR, which have none. This needs an open
port in the firewall there.

A device that the dotfiles do not know gets its folder in `hosts`. `bootstrap` can run again after something failed.

`mshell init` creates new dotfiles in `~/dotfiles`: the folders and settings, and with `--current` also the
configuration, shell files and packages of this device. It commits nothing, so that you can look for secrets first.

`mshell.json` holds what `bootstrap` needs, too:

```json
{
  "clone": { ".oh-my-zsh": "https://github.com/ohmyzsh/ohmyzsh.git" },
  "services": ["NetworkManager.service"],
  "user_services": ["wayscriber.service"]
}
```

## Packages

For Arch, with pacman and yay. `packages/shared.txt` in the dotfiles lists what all devices have, and
`packages/<hostname>.txt` what only one has.

| Command | |
| --- | --- |
| `mshell install <package>...` | Installs from the repositories, or else the AUR, and adds to the list of this device. With `--shared` to that of all |
| `mshell update` | Updates both. With `--tools` also those from uv, pnpm, cargo and dotnet, to their latest versions |
| `mshell remove <package>...` | Removes, also from the list. If it was shared, the other devices keep it in their own lists. With `--shared` it leaves all lists |
| `mshell packages` | Shows what is missing here, and what is in no list |
| `mshell packages sync` | Installs what is missing. With `--remove` also removes what is in no list |

Tools from uv, pnpm, cargo and dotnet are in the same lists, with a prefix: `mshell install uv:ruff`,
`mshell remove pnpm:@angular/cli`. Those built from a local folder or a repository are left out. sudo asks for the password once, at the start, and stays valid until the end.

A line `## CLI tools` in a list starts a category. `mshell install --category cli bat` puts a package there, also one that
is installed already; the start of the name is enough. Without it a package goes where another list has it, or else under
`## Unsorted`. For a new category, write its line in a list.

`# redundant: <why>` after a package keeps it from being installed by `sync` and `bootstrap`; `mshell packages` shows those
that are still here. A line `# without: Games, Fonts` in the list of a device leaves out categories of the shared list, as
`bootstrap` writes it.

`# setcap: <capabilities>` after a package lets its program, `/usr/bin/<package>`, do without root what these allow.
`install`, `sync` and `bootstrap` set them, with a hook in `/etc/pacman.d/hooks` that repeats it after each update of the
package. [Mission Center](https://missioncenter.io), for example, shows the network usage of each app with:

```
nethogs # setcap: cap_net_admin,cap_net_raw,cap_dac_read_search,cap_sys_ptrace+pe
```

`install` leaves alone what is up to date. With `--force` it downloads and installs it again, without the cache of
pacman. `update --force` downloads the databases again. dotnet tools have no such option, so `--force` only updates them.

They do not ask for confirmation unless given `--confirm`, except for `sync`, which always asks. `mshell --help` has the other
options.

`install.sh` puts the latest release into `~/.cargo/bin`, or in a clone what it builds there; run it again to update. What comes next is in [docs/plan.md](docs/plan.md).

`cargo test` checks the rules, and the packages with a pacman that only pretends, and `scripts/nested-test.sh` tries them in an invisible niri; that needs weston
and jq.

License: GPL-3.0-or-later
