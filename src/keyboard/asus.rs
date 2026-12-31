//! The light of ASUS laptops, ROG and TUF, over the service of asusctl.
//!
//! Through `busctl`, which every systemd has. The service knows which effects the model has, and what was
//! set last; the keyboard itself could not be asked.

use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;

use super::{Change, Color, Colors, Effect, Light, MAX_BRIGHTNESS, describe, effect};

const SERVICE: &str = "xyz.ljones.Asusd";
const INTERFACE: &str = "xyz.ljones.Aura";
const LOOK: &str = "(uu(yyy)(yyy)ss)";
/// TUF laptops take no direction.
const TUF: u8 = 2;

/// With the numbers of asusctl.
pub const EFFECTS: [Effect; 12] = [
    effect(0, "solid", Colors::One, false),
    effect(1, "breathing", Colors::One, true),
    effect(3, "wave", Colors::Rainbow, true),
    effect(2, "cycle", Colors::Rainbow, true),
    effect(4, "star", Colors::One, true),
    effect(5, "rain", Colors::Rainbow, true),
    effect(8, "ripples", Colors::One, true),
    effect(10, "pulse", Colors::One, false),
    effect(6, "highlight", Colors::One, true),
    effect(7, "laser", Colors::One, true),
    effect(11, "comet", Colors::One, false),
    effect(12, "flash", Colors::One, false),
];

/// In the words of asusctl, but in small letters.
const DIRECTIONS: [&str; 4] = ["right", "left", "up", "down"];
/// Each with the speed that it is shown as.
const SPEEDS: [(&str, u8); 3] = [("Low", 1), ("Med", 3), ("High", 5)];
/// Off, low, medium and high, as shown.
const BRIGHTNESS: [u8; 4] = [0, 1, 2, MAX_BRIGHTNESS];

/// Effect, zone, first and second color, speed, direction.
type Look = (u8, u8, [u8; 3], [u8; 3], String, String);

#[derive(Debug, Clone, PartialEq)]
struct Keyboard {
    path: String,
    kind: u8,
    effects: Vec<Effect>,
    look: Look,
    /// From 0 to 3.
    brightness: u8,
}

#[derive(Deserialize)]
struct Property<T> {
    #[serde(rename = "type")]
    kind: String,
    data: T,
}

impl Keyboard {
    /// From all objects of the service. Nothing if none of them is a keyboard.
    fn parse(json: &[u8]) -> Result<Option<Self>> {
        let answer: Value = serde_json::from_slice(json)?;
        let objects = answer["data"][0].as_object().context("no objects")?;
        let Some((path, properties)) = objects
            .iter()
            .find_map(|(path, object)| Some((path, object.get(INTERFACE)?)))
        else {
            return Ok(None);
        };
        let number = |name: &str| -> Result<u8> {
            let property = Property::<u8>::deserialize(&properties[name]);
            Ok(property.with_context(|| name.to_owned())?.data)
        };
        let look = Property::<Look>::deserialize(&properties["LedModeData"]);
        let look = look.context("LedModeData")?;
        ensure!(look.kind == LOOK, "LedModeData is {}", look.kind);
        let modes = Property::<Vec<u8>>::deserialize(&properties["SupportedBasicModes"]);
        let modes = modes.context("SupportedBasicModes")?.data;
        let effects = EFFECTS.into_iter();
        Ok(Some(Self {
            path: path.clone(),
            kind: number("DeviceType")?,
            effects: effects
                .filter(|effect| modes.contains(&effect.id))
                .collect(),
            look: look.data,
            brightness: number("Brightness")?,
        }))
    }

    fn effect(&self) -> Option<&Effect> {
        self.effects.iter().find(|effect| effect.id == self.look.0)
    }

    fn directions(&self, effect: &Effect) -> &'static [&'static str] {
        if effect.name == "wave" && self.kind != TUF {
            &DIRECTIONS
        } else {
            &[]
        }
    }

    fn shown_brightness(&self) -> u8 {
        let shown = BRIGHTNESS.get(usize::from(self.brightness));
        *shown.unwrap_or(&MAX_BRIGHTNESS)
    }

    fn changed(&self, change: &Change) -> Result<Self> {
        let effect = change.effect(&self.effects, self.effect())?;
        let mut new = self.clone();
        new.look.0 = effect.id;
        if let Some(Color::One(color)) = change.color {
            new.look.2 = color;
        }
        if let Some(speed) = change.speed {
            let (name, _) = SPEEDS[usize::from(speed / 2)];
            name.clone_into(&mut new.look.4);
        }
        if let Some(direction) = change.direction(effect, self.directions(effect))? {
            new.look.5 = capitalized(DIRECTIONS[direction]);
        }
        let shown = self.shown_brightness();
        let brightness = change.brightness(shown);
        if brightness != shown {
            // Of the four that asusctl has, the next one that is not darker.
            new.brightness = (brightness * 3).div_ceil(MAX_BRIGHTNESS);
        }
        Ok(new)
    }

    /// The commands that make this out of `old`.
    fn writes(&self, old: &Self) -> Vec<Vec<String>> {
        let mut writes = Vec::new();
        let property = |name: &str, kind: &str| {
            ["set-property", SERVICE, &self.path, INTERFACE, name, kind].map(str::to_owned)
        };
        if self.look != old.look {
            let (effect, zone, first, second, speed, direction) = &self.look;
            let numbers = [effect, zone].into_iter().chain(first).chain(second);
            let mut write = property("LedModeData", LOOK).to_vec();
            write.extend(numbers.map(u8::to_string));
            write.extend([speed.clone(), direction.clone()]);
            writes.push(write);
        }
        // An effect also switches the light on, if it was off.
        if self.brightness != old.brightness || old.brightness == 0 && !writes.is_empty() {
            let mut write = property("Brightness", "u").to_vec();
            write.push(self.brightness.to_string());
            writes.push(write);
        }
        writes
    }

    fn describe(&self) -> String {
        let Some(effect) = self.effect() else {
            return "an effect that mshell does not know".to_owned();
        };
        let (_, _, color, _, speed, direction) = &self.look;
        let speed = SPEEDS.iter().find(|(name, _)| name == speed);
        let directions = self.directions(effect).iter();
        describe(
            effect,
            (effect.colors == Colors::One).then_some(*color),
            self.shown_brightness(),
            speed.map_or(3, |(_, shown)| *shown),
            directions
                .copied()
                .find(|name| direction.eq_ignore_ascii_case(name)),
        )
    }
}

fn capitalized(word: &str) -> String {
    let (first, rest) = word.split_at(1);
    first.to_uppercase() + rest
}

/// Changes it, or returns how it is. Nothing if there is no such keyboard, or no asusctl.
pub fn run(change: Option<&Change>) -> Result<Option<Light>> {
    let output = Command::new("busctl")
        .args(["--system", "--json=short", "call", SERVICE, "/"])
        .args(["org.freedesktop.DBus.ObjectManager", "GetManagedObjects"])
        .stderr(Stdio::null())
        .output();
    let Some(output) = output.ok().filter(|output| output.status.success()) else {
        return Ok(None);
    };
    let old = Keyboard::parse(&output.stdout).context("asusctl has another version")?;
    let Some(old) = old else {
        return Ok(None);
    };
    let new = match change {
        Some(change) => old.changed(change)?,
        None => old.clone(),
    };
    for write in new.writes(&old) {
        let status = Command::new("busctl").arg("--system").args(&write).status();
        ensure!(status?.success(), "asusctl did not take the change");
    }
    Ok(Some(Light {
        text: new.describe(),
        brightness: new.effect().map(|_| new.shown_brightness()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `busctl` prints it, with the effects of a TUF F15.
    const ANSWER: &str = r#"{"type":"a{oa{sa{sv}}}","data":[{
        "/xyz/ljones":{"xyz.ljones.Platform":{"X":{"type":"b","data":true}}},
        "/xyz/ljones/aura/tuf":{"xyz.ljones.Aura":{
            "DeviceType":{"type":"u","data":2},
            "Brightness":{"type":"u","data":3},
            "SupportedBasicModes":{"type":"au","data":[0,1,2,3,10]},
            "LedModeData":{"type":"(uu(yyy)(yyy)ss)","data":[0,0,[166,0,0],[0,0,0],"Med","Right"]}}}}]}"#;

    fn keyboard() -> Keyboard {
        Keyboard::parse(ANSWER.as_bytes()).unwrap().unwrap()
    }

    fn after(old: &Keyboard, args: &[&str]) -> Result<Keyboard> {
        old.changed(&Change::parse(args)?)
    }

    fn shown(args: &[&str]) -> String {
        after(&keyboard(), args).unwrap().describe()
    }

    #[test]
    fn the_same_words_work() {
        assert_eq!(shown(&[]), "solid a60000 --brightness 4");
        assert_eq!(
            shown(&["breathing", "blue", "-s", "5", "-b", "1"]),
            "breathing 0000ff --brightness 1 --speed 5"
        );
        assert_eq!(shown(&["wave"]), "wave rainbow --brightness 4 --speed 3");
        let wave = after(&keyboard(), &["wave"]).unwrap();
        let red = after(&wave, &["red"]).unwrap();
        assert_eq!(red.describe(), "solid ff0000 --brightness 4");
    }

    #[test]
    fn levels_are_as_near_as_possible() {
        let brightness = |level| after(&keyboard(), &["-b", level]).unwrap().brightness;
        assert_eq!(["0", "1", "2", "3", "4"].map(brightness), [0, 1, 2, 3, 3]);
        let speed = |level| after(&keyboard(), &["wave", "-s", level]).unwrap().look.4;
        let speeds = ["1", "2", "3", "4", "5"].map(speed);
        assert_eq!(speeds, ["Low", "Med", "Med", "High", "High"]);
    }

    #[test]
    fn a_model_has_only_some() {
        for args in [
            &["spiral"][..],
            &["star"],
            &["solid", "rainbow"],
            &["cycle", "red"],
            &["wave", "-d", "left"],
        ] {
            assert!(after(&keyboard(), args).is_err(), "{args:?}");
        }
        let mut rog = keyboard();
        rog.kind = 0;
        assert_eq!(after(&rog, &["wave", "-d", "left"]).unwrap().look.5, "Left");
    }

    #[test]
    fn writes_only_what_changes() {
        let old = keyboard();
        assert!(old.writes(&old).is_empty());
        let off = after(&old, &["off"]).unwrap();
        assert_eq!(off.writes(&old).len(), 1);
        let blue = after(&old, &["blue"]).unwrap().writes(&old);
        assert_eq!(blue.len(), 1);
        assert_eq!(
            blue[0][5..].join(" "),
            "(uu(yyy)(yyy)ss) 0 0 0 0 255 0 0 0 Med Right"
        );
    }

    #[test]
    fn off_stays_off() {
        let off = after(&keyboard(), &["breathing", "off"]).unwrap();
        // asusctl would light it up for this.
        let slow = after(&off, &["-s", "1"]).unwrap();
        let writes = slow.writes(&off);
        assert_eq!(writes[1][4..], ["Brightness", "u", "0"]);
        assert_eq!(after(&off, &["on"]).unwrap().brightness, 3);
    }

    #[test]
    fn other_answers() {
        let none = r#"{"data":[{"/xyz/ljones":{"xyz.ljones.Platform":{}}}]}"#;
        assert_eq!(Keyboard::parse(none.as_bytes()).unwrap(), None);
        let other = ANSWER.replace("(uu(yyy)", "(us(yyy)");
        assert!(Keyboard::parse(other.as_bytes()).is_err());
    }
}
