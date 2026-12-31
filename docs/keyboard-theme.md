# Task: the keyboard follows the theme

For an agent. The work is in `~/Projects/noctalia-plugins`, in the plugins `msettings` and `wallpaper-select`; mshell
already has what they need. State of 2026-12-31. Read `.agent/skill/noctalia-plugins/SKILL.MD` and
`msettings/README.md` there first.

## Goal

When a theme is applied on the Themes page of msettings, or by a wallpaper that belongs to it, the keyboard takes a
color that fits. The user can choose per theme what the keyboard does, and per device whether it takes part at all.

## What mshell offers

```sh
mshell keyboard                      # prints e.g.: wave rainbow --brightness 4 --speed 3 --direction right
mshell keyboard 625a9a               # only the color; also with # in front
mshell keyboard breathing 625a9a --speed 2
```

- The output is in the words that set it, so it can be kept and given back as arguments.
- It needs about 0.2 seconds to read and 0.3 to write. It writes only if something changes, and quick calls wait for
  each other.
- Effects, colors and options: `mshell keyboard --help`. Rules and names are in `src/keyboard.rs`
  and `src/keyboard/`.
- The same command works for the ALU87A of pc995-btw and the ASUS laptop nb995-btw. They share `solid`, `breathing`,
  `wave`, `cycle`, `star`, `rain` and `ripples`, but the TUF laptop has only `solid`, `breathing`, `cycle`, `pulse`
  and mostly `wave`. For an effect that is missing, mshell gives an error with the names it has.

## Where it belongs

msettings only lists and edits themes. `wallpaper-select` applies them, so the call belongs there, in
`runWallustAndReload` of `wallpaper-select/lib/wallpaper.luau`, in the callback where wallust is done and kitty and
niri are reloaded. All of these pass through it: a theme, a wallpaper, a random one, the start of the shell, and
`recolor` after a theme was edited. `reapply`, after a monitor came back, does not, and that is right.

## Suggested design

1. **Per theme:** an optional field in the palette file, next to `wallpapers` and `desktop`. Without it, the keyboard
   gets the default color and keeps its effect. `Theme.load` in `wallpaper-select/lib/theme.luau` copies single
   fields, so it has to copy this one, too. `Themes.save` of msettings writes back the whole file and keeps it.

   ```json
   "keyboard": { "effect": "breathing", "color": "#734bb9" }
   ```

2. **The default color:** `desktop.color12` of the theme. Not `dark.primary`: it is pastel (`#D7BAFF`, `#C3C6D3`), and
   on LEDs that is nearly white. `color12` can be gray as well (`#b2b1b5` in Suoming's Crimson Reverie), so consider raising
   the saturation, and let the user look at the result.
3. **Wallpapers without a theme:** `color12` from `~/.config/host/rofi/colors.rasi`, which wallust has just written.
   msettings reads that file in `readColors` of `lib/themes.luau`.
4. **Per device:** off unless a file in `~/.config/host` says otherwise, as kitty does with its `theme.conf`. Do not
   use `noctalia.getSetting()` for it: the comment at the top of `theme.luau` explains why.
5. **In msettings:** a switch for this device, and in the theme editor the effect and the color of the keyboard, with
   the color picker that is there. Save in `onChangeEnd` only, as the other colors do: the keyboard stores each change.
   Texts go into `translations/en.json` and `sk.json`.

## What goes wrong easily

- **`mshell` is not in the `PATH` of Noctalia.** Call `noctalia.expandPath("~/.cargo/bin/mshell")`.
- **The installed mshell can be too old** for `keyboard`. Run `sh install.sh` in this repository, or make a release
  for the other devices.
- **Errors become notifications.** Without a terminal, mshell shows each error on the desktop, also "no keyboard
  here that mshell knows". On a device without one that would be one with every wallpaper, so check the switch before
  calling, not the exit status after it.
- **Themes are shared, effects are not.** The palettes are the same on all devices. So offer only the effects that
  both have, `solid`, `breathing`, `cycle` and `wave`, or store the effect per device and only the color per theme.
- **A color switches the light on.** If it is off, a new color or effect sets full brightness. So ask with
  `mshell keyboard` first, and leave the keyboard alone if the output has `--brightness 0`.
- **A color alone can change the effect.** `spiral`, `cycle`, `random` and `star` have no color on the ALU87A, and `wave`
  and `cycle` none on ASUS, so mshell goes to `solid`. Naming one of them together with a color is an error; for these, call it without the color.
- **The profile matters.** The keyboard stores the light in the profile that is in use.
- Use `noctalia.runAsync` with a list of arguments, not a shell string, because the values come from a file.

## For the laptop

The first version of `wallpaper-select/lib/keyboard.luau` knows only the ALU87A. Before the switch is turned on for an
ASUS laptop:

- A theme with `wave` and a color is an error there, because `wave` has no color. An effect that the laptop does not
  have is one, too. Each would be a notification with every wallpaper.
- So fall back to the color alone if the effect does not fit. Which keyboard it is shows
  `/sys/class/leds/asus::kbd_backlight`; an ALU87A that is plugged in still comes first.

## Done when

- [ ] Changing between two themes changes the keyboard, and so does setting a wallpaper of a theme.
- [ ] Editing the color in the theme editor shows on the keyboard when the picker is released.
- [ ] A wallpaper without a theme gives a color, too.
- [ ] `mshell keyboard off`, then another theme: it stays off.
- [ ] With the switch off, and on a device without this keyboard: no call and no notification.
- [ ] The READMEs of both plugins describe the field and the switch.

The user has to look at the keyboard; `mshell keyboard` only shows what is stored.
