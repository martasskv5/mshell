//! The light of the keyboard: what the command says, and which keyboard is there.

mod alu87a;
mod asus;

use std::{fmt::Write, fs};

use anyhow::{Context, Result, bail};

use crate::{state, toggle};

pub const USAGE: &str = "\
  keyboard [effect] [color|rainbow] [options]
                              Show or change the light of a Dark Project ALU87A, or else that of an ASUS laptop
                              with asusctl. What is not named stays
    effects                   solid, breathing, wave, cycle, star, rain, ripples
      only ALU87A             spiral, random, river, sine, trigger, discharge; footprint: all is lit, and pressed
                              keys go dark
      only ASUS               pulse, highlight, laser, comet, flash; each model has only some
    colors                    red, orange, yellow, green, cyan, blue, purple, pink, white, or as in ff8800
    off, on                   Switch the light
    pause, resume             Dark while nobody is there, and then as bright as before
    -b, --brightness <0-4>
    -s, --speed <1-5>
    -d, --direction <name>    wave: left, right, up, down; spiral: clockwise, counterclockwise";

const MAX_BRIGHTNESS: u8 = 4;
/// The brightness to go back to.
const PAUSED: &str = "keyboard-paused";
const MAX_SPEED: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Colors {
    One,
    OneOrRainbow,
    Rainbow,
}

#[derive(Debug, Clone, PartialEq)]
struct Effect {
    id: u8,
    name: &'static str,
    colors: Colors,
    has_speed: bool,
}

const fn effect(id: u8, name: &'static str, colors: Colors, has_speed: bool) -> Effect {
    Effect {
        id,
        name,
        colors,
        has_speed,
    }
}

const NAMED_COLORS: [(&str, [u8; 3]); 9] = [
    ("red", [255, 0, 0]),
    ("orange", [255, 128, 0]),
    ("yellow", [255, 255, 0]),
    ("green", [0, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("blue", [0, 0, 255]),
    ("purple", [128, 0, 255]),
    ("pink", [255, 0, 128]),
    ("white", [255, 255, 255]),
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Color {
    One([u8; 3]),
    Rainbow,
}

#[derive(Debug, Default, PartialEq)]
struct Change<'a> {
    effect: Option<&'a str>,
    color: Option<Color>,
    is_on: bool,
    brightness: Option<u8>,
    speed: Option<u8>,
    direction: Option<&'a str>,
}

impl<'a> Change<'a> {
    fn parse(args: &[&'a str]) -> Result<Self> {
        let mut change = Self::default();
        let mut args = args.iter();
        while let Some(&arg) = args.next() {
            let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
            match arg {
                "-b" | "--brightness" => {
                    change.brightness = Some(number(arg, value()?, 0, MAX_BRIGHTNESS)?);
                }
                "-s" | "--speed" => change.speed = Some(number(arg, value()?, 1, MAX_SPEED)?),
                "-d" | "--direction" => change.direction = Some(value()?),
                "off" => change.brightness = Some(0),
                "on" => change.is_on = true,
                "rainbow" => change.color = Some(Color::Rainbow),
                _ if arg.starts_with('-') => bail!("unknown option `{arg}`\n{USAGE}"),
                _ => {
                    if effects().any(|effect| effect.name == arg) {
                        change.effect = Some(arg);
                    } else if let Some(color) = color(arg) {
                        change.color = Some(Color::One(color));
                    } else {
                        bail!("`{arg}` is neither an effect nor a color\n{USAGE}");
                    }
                }
            }
        }
        Ok(change)
    }

    /// The effect that comes out of it. `current` is nothing if it is none of `effects`.
    fn effect<'e>(&self, effects: &'e [Effect], current: Option<&'e Effect>) -> Result<&'e Effect> {
        let find = |name| effects.iter().find(|effect| effect.name == name);
        let effect = if let Some(name) = self.effect {
            find(name).with_context(|| {
                let names: Vec<_> = effects.iter().map(|effect| effect.name).collect();
                format!("this keyboard has no {name}, only {}", names.join(", "))
            })?
        } else if let Some(Color::One(_)) = self.color
            && current.is_none_or(|effect| effect.colors == Colors::Rainbow)
        {
            // Without the name of an effect, the color matters more than the effect.
            find("solid").context("this keyboard has no colors")?
        } else {
            current.context("mshell does not know the effect it has now; name one, too")?
        };
        let name = effect.name;
        match self.color {
            Some(Color::One(_)) if effect.colors == Colors::Rainbow => bail!("{name} has no color"),
            Some(Color::Rainbow) if effect.colors == Colors::One => {
                bail!("{name} has only one color")
            }
            _ => {}
        }
        if self.speed.is_some() && !effect.has_speed {
            bail!("{name} has no speed");
        }
        Ok(effect)
    }

    /// From 0 to 4.
    fn brightness(&self, current: u8) -> u8 {
        let lights_up = self.is_on || self.effect.is_some() || self.color.is_some();
        self.brightness.unwrap_or(if current == 0 && lights_up {
            MAX_BRIGHTNESS
        } else {
            current
        })
    }

    /// The number of the direction, if there is one to change.
    fn direction(&self, effect: &Effect, names: &[&str]) -> Result<Option<usize>> {
        let (Some(direction), name) = (self.direction, effect.name) else {
            return Ok(None);
        };
        if names.is_empty() {
            bail!("{name} has no direction");
        }
        let number = names.iter().position(|name| *name == direction);
        let number = number
            .with_context(|| format!("{name} goes {}, not `{direction}`", names.join(" or ")))?;
        Ok(Some(number))
    }
}

fn number(option: &str, value: &str, min: u8, max: u8) -> Result<u8> {
    let number = value.parse().ok();
    number
        .filter(|number| (min..=max).contains(number))
        .with_context(|| format!("{option} is from {min} to {max}, not `{value}`"))
}

fn color(text: &str) -> Option<[u8; 3]> {
    if let Some((_, color)) = NAMED_COLORS.iter().find(|(name, _)| *name == text) {
        return Some(*color);
    }
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let [_, red, green, blue] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([red, green, blue])
}

fn effects() -> impl Iterator<Item = &'static Effect> {
    alu87a::EFFECTS.iter().chain(&asus::EFFECTS)
}

/// In the words that change it.
fn describe(
    effect: &Effect,
    color: Option<[u8; 3]>,
    brightness: u8,
    speed: u8,
    direction: Option<&str>,
) -> String {
    let mut text = effect.name.to_owned();
    let written = if let Some([red, green, blue]) = color {
        write!(text, " {red:02x}{green:02x}{blue:02x}")
    } else {
        write!(text, " rainbow")
    };
    written
        .and_then(|()| write!(text, " --brightness {brightness}"))
        .and_then(|()| match effect.has_speed {
            true => write!(text, " --speed {speed}"),
            false => Ok(()),
        })
        .and_then(|()| match direction {
            Some(direction) => write!(text, " --direction {direction}"),
            None => Ok(()),
        })
        .expect("a String takes everything");
    text
}

/// How it is now.
struct Light {
    text: String,
    /// Nothing if mshell does not know the effect.
    brightness: Option<u8>,
}

/// Changes it, or only looks. Nothing if there is no keyboard that mshell knows.
fn change(change: Option<&Change>) -> Result<Option<Light>> {
    // The one that was plugged in is the one in use, also at a laptop.
    if let Some(light) = alu87a::run(change)? {
        return Ok(Some(light));
    }
    asus::run(change)
}

/// For when the monitors go off. Not an error without a keyboard, because it runs on all devices.
fn pause() -> Result<()> {
    let brightness = change(None)?.and_then(|light| light.brightness);
    // Dark already: switched off, or paused before.
    let Some(brightness) = brightness.filter(|brightness| *brightness > 0) else {
        return Ok(());
    };
    // Before it goes dark. In a place that outlives a restart, because the keyboard stays dark, too.
    let file = toggle::dir()?.join(PAUSED);
    state::replace(&file, brightness.to_string().as_bytes())?;
    set_brightness(0)
}

fn resume() -> Result<()> {
    let file = toggle::dir()?.join(PAUSED);
    let Ok(text) = fs::read_to_string(&file) else {
        return Ok(());
    };
    let brightness = text.trim().parse().unwrap_or(MAX_BRIGHTNESS);
    // Something else may have lit it up meanwhile, like a new theme.
    if change(None)?.is_some_and(|light| light.brightness == Some(0)) {
        set_brightness(brightness.min(MAX_BRIGHTNESS))?;
    }
    fs::remove_file(file)?;
    Ok(())
}

fn set_brightness(brightness: u8) -> Result<()> {
    let wanted = Change {
        brightness: Some(brightness),
        ..Change::default()
    };
    change(Some(&wanted)).map(drop)
}

pub fn run(args: &[&str]) -> Result<()> {
    if let ["--help" | "-h"] = args {
        println!("  {USAGE}");
        return Ok(());
    }
    match args {
        ["pause"] => return pause(),
        ["resume"] => return resume(),
        _ => {}
    }
    let wanted = Change::parse(args)?;
    let light = change((!args.is_empty()).then_some(&wanted))?.context(
        "no keyboard here that mshell knows: neither a Dark Project ALU87A, nor an ASUS laptop with asusd running",
    )?;
    if args.is_empty() {
        println!("{}", light.text);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_values() {
        for args in [
            &["-b", "5"][..],
            &["-s", "0"],
            &["-s"],
            &["ff88"],
            &["+f8800"],
            &["--fast"],
        ] {
            assert!(Change::parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn the_help_names_everything() {
        let words: Vec<_> = USAGE.split([' ', ',', ':', ';', '\n']).collect();
        let names = NAMED_COLORS.map(|(name, _)| name);
        for name in effects().map(|effect| effect.name).chain(names) {
            assert!(words.contains(&name), "{name}");
        }
    }
}
