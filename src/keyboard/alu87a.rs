//! The light of the Dark Project ALU87A keyboard, which calls itself `DPKB_MIDNIGHT_87_ANSI`.
//!
//! The protocol is not public; this is what <https://software.darkproject.eu/> does. Everything goes through
//! feature report 7. The keyboard keeps a block of settings for each of its three profiles, with more than
//! the light in it. So this reads the block, changes only the light, and writes it back as a whole.

use std::{
    fmt,
    fs::{self, File},
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

use anyhow::{Context, Result, ensure};

use super::{Change, Color, Colors, Effect, Light, describe, effect};

const DEVICE: &str = ":0000342D:0000E40F";
/// The descriptor of the one interface that takes the settings starts with its usage page.
const USAGE_PAGE: [u8; 3] = [0x06, 0x01, 0xff];

/// With the number of the report in front.
const LENGTH: usize = 256;
const REPORT: u8 = 7;
const WRITE_SETTINGS: u8 = 2;
const READ_PROFILE: u8 = 0x81;
const READ_SETTINGS: u8 = 0x82;

// Places in the settings. The first three are followed by one byte for each effect.
const EFFECT: usize = 9;
const BRIGHTNESS: usize = 10;
const SLOWNESS: usize = 24;
const COLORS: usize = 38;
const WAVE_DIRECTION: usize = 52;
const OWN_COLORS: usize = 53;
/// Eight of each, of which only the first is used here.
const RED: usize = 59;
const GREEN: usize = 67;
const BLUE: usize = 75;
const LAST_COLOR: usize = 83;
const SPIRAL_DIRECTION: usize = 84;

const RAINBOW: u8 = 8;
/// Speed 5 is 1 for the keyboard, and speed 1 is 5.
const SPEEDS: u8 = 6;

const SOLID: Effect = effect(5, "solid", Colors::One, false);
const BREATHING: Effect = effect(3, "breathing", Colors::OneOrRainbow, true);
const WAVE: Effect = effect(0, "wave", Colors::OneOrRainbow, true);
const SPIRAL: Effect = effect(6, "spiral", Colors::Rainbow, true);

/// Number 14, with a color for each key, is left out: it has no brightness and speed of its own.
pub const EFFECTS: [Effect; 14] = [
    SOLID,
    BREATHING,
    WAVE,
    SPIRAL,
    effect(1, "cycle", Colors::Rainbow, true),
    effect(2, "random", Colors::Rainbow, true),
    effect(7, "star", Colors::Rainbow, true),
    effect(8, "river", Colors::OneOrRainbow, false),
    effect(12, "sine", Colors::OneOrRainbow, true),
    effect(13, "rain", Colors::OneOrRainbow, true),
    effect(4, "footprint", Colors::OneOrRainbow, true),
    effect(9, "ripples", Colors::OneOrRainbow, false),
    effect(10, "trigger", Colors::OneOrRainbow, true),
    effect(11, "discharge", Colors::OneOrRainbow, true),
];

/// As the keyboard numbers them.
const WAVE_DIRECTIONS: [&str; 4] = ["right", "left", "down", "up"];
const SPIRAL_DIRECTIONS: [&str; 2] = ["clockwise", "counterclockwise"];

#[derive(Clone, PartialEq)]
struct Settings([u8; LENGTH]);

impl Settings {
    /// Nothing if each key has a color of its own.
    fn effect(&self) -> Option<&'static Effect> {
        EFFECTS.iter().find(|effect| effect.id == self.0[EFFECT])
    }

    /// Of the byte for this effect.
    fn at(&mut self, place: usize, effect: &Effect) -> &mut u8 {
        &mut self.0[place + usize::from(effect.id)]
    }

    fn apply(&mut self, change: &Change) -> Result<()> {
        let effect = change.effect(&EFFECTS, self.effect())?;
        let (place, names) = directions(effect);
        let direction = change.direction(effect, names)?;

        if self.0[EFFECT] != effect.id {
            self.0[EFFECT] = effect.id;
            self.0[OWN_COLORS] = 0;
            // As the web app does it, whatever it means.
            self.0[LAST_COLOR] = if *effect == BREATHING { 0 } else { 8 };
        }
        match change.color {
            Some(Color::One([red, green, blue])) => {
                *self.at(COLORS, effect) = 0;
                self.0[RED] = red;
                self.0[GREEN] = green;
                self.0[BLUE] = blue;
            }
            Some(Color::Rainbow) => *self.at(COLORS, effect) = RAINBOW,
            // It would show that color in no other way.
            None if effect.colors == Colors::One => *self.at(COLORS, effect) = 0,
            None => {}
        }
        if let Some(speed) = change.speed {
            *self.at(SLOWNESS, effect) = SPEEDS - speed;
        }
        if let Some(direction) = direction {
            self.0[place] = u8::try_from(direction)?;
        }
        let brightness = self.at(BRIGHTNESS, effect);
        *brightness = change.brightness(*brightness);
        Ok(())
    }
}

/// Where it is, and the names. Empty if the effect has none.
fn directions(effect: &Effect) -> (usize, &'static [&'static str]) {
    if *effect == SPIRAL {
        (SPIRAL_DIRECTION, &SPIRAL_DIRECTIONS)
    } else if *effect == WAVE {
        (WAVE_DIRECTION, &WAVE_DIRECTIONS)
    } else {
        (WAVE_DIRECTION, &[])
    }
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Some(effect) = self.effect() else {
            return write!(f, "a color for each key");
        };
        let at = |place: usize| self.0[place + usize::from(effect.id)];
        let has_color = effect.colors == Colors::One
            || effect.colors == Colors::OneOrRainbow && at(COLORS) != RAINBOW;
        let color = has_color.then(|| [RED, GREEN, BLUE].map(|place| self.0[place]));
        let speed = SPEEDS.saturating_sub(at(SLOWNESS));
        let (place, names) = directions(effect);
        let direction = names.get(usize::from(self.0[place])).copied();
        f.write_str(&describe(effect, color, at(BRIGHTNESS), speed, direction))
    }
}

/// Changes it, or returns how it is. Nothing if there is no such keyboard.
pub fn run(change: Option<&Change>) -> Result<Option<Light>> {
    let Some(path) = find(Path::new("/sys/class/hidraw"))? else {
        return Ok(None);
    };
    let keyboard = Keyboard::open(&path)?;
    let old = keyboard.settings()?;
    let mut new = old.clone();
    if let Some(change) = change {
        new.apply(change)?;
    }
    if new != old {
        keyboard.write(&new)?;
    }
    Ok(Some(Light {
        text: new.to_string(),
        brightness: new
            .effect()
            .map(|effect| new.0[BRIGHTNESS + usize::from(effect.id)]),
    }))
}

struct Keyboard(File);

impl Keyboard {
    fn open(path: &Path) -> Result<Self> {
        let file = File::options().read(true).write(true).open(path);
        let file = file
            .with_context(|| format!("{} (the README has the udev rule for it)", path.display()))?;
        // Its answers do not say who asked, so two quick key presses must not mix.
        file.lock().with_context(|| path.display().to_string())?;
        Ok(Self(file))
    }

    /// Of the profile that is in use.
    fn settings(&self) -> Result<Settings> {
        let profile = self.ask(READ_PROFILE, 0)?[2];
        ensure!(
            (1..=3).contains(&profile),
            "the keyboard has an unknown profile {profile}"
        );
        let answer = self.ask(READ_SETTINGS, profile)?;
        ensure!(
            answer[2] == profile && answer[EFFECT] <= 14,
            "the keyboard answers with settings that mshell does not know"
        );
        Ok(Settings(answer))
    }

    fn write(&self, settings: &Settings) -> Result<()> {
        let mut report = settings.0;
        report[1] = WRITE_SETTINGS;
        self.send(&mut report)
    }

    fn ask(&self, command: u8, profile: u8) -> Result<[u8; LENGTH]> {
        let mut report = [0; LENGTH];
        report[..3].copy_from_slice(&[REPORT, command, profile]);
        self.send(&mut report)?;
        let mut answer = [0; LENGTH];
        answer[0] = REPORT;
        let length = feature_report(&self.0, 0x07, &mut answer).context("read the keyboard")?;
        // What is missing would be written back as zeros.
        ensure!(
            length == LENGTH && answer[..2] == [REPORT, command],
            "the keyboard gives no answer that mshell knows"
        );
        Ok(answer)
    }

    fn send(&self, report: &mut [u8; LENGTH]) -> Result<()> {
        feature_report(&self.0, 0x06, report).context("write to the keyboard")?;
        // As the web app does. It is not ready for the next one before.
        sleep(Duration::from_millis(100));
        Ok(())
    }
}

/// `HIDIOCSFEATURE` is number 6, and `HIDIOCGFEATURE` 7. Returns the length.
fn feature_report(device: &File, number: u32, report: &mut [u8; LENGTH]) -> io::Result<usize> {
    let request = libc::_IOWR::<[u8; LENGTH]>(u32::from(b'H'), number);
    // SAFETY: the request holds the length of the report, so the kernel stays inside of it.
    let length = unsafe { libc::ioctl(device.as_raw_fd(), request, report.as_mut_ptr()) };
    usize::try_from(length).map_err(|_| io::Error::last_os_error())
}

fn find(devices: &Path) -> Result<Option<PathBuf>> {
    let Ok(entries) = fs::read_dir(devices) else {
        return Ok(None);
    };
    for entry in entries {
        let entry = entry?;
        let device = entry.path().join("device");
        // Empty if it was unplugged meanwhile.
        let about = fs::read_to_string(device.join("uevent")).unwrap_or_default();
        let descriptor = fs::read(device.join("report_descriptor")).unwrap_or_default();
        let is_it = about
            .lines()
            .any(|line| line.starts_with("HID_ID=") && line.ends_with(DEVICE));
        if is_it && descriptor.starts_with(&USAGE_PAGE) {
            return Ok(Some(Path::new("/dev").join(entry.file_name())));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a real one answered: a wave in all colors.
    fn settings() -> Settings {
        let mut bytes = [0; LENGTH];
        bytes[..9].copy_from_slice(&[7, 0x82, 1, 0, 0, 0x68, 0, 0, 1]);
        bytes[BRIGHTNESS..SLOWNESS].fill(4);
        bytes[SLOWNESS..COLORS].fill(2);
        bytes[SLOWNESS] = 3;
        bytes[COLORS..WAVE_DIRECTION].fill(8);
        bytes[RED] = 255;
        bytes[83..88].copy_from_slice(&[8, 1, 5, 5, 8]);
        Settings(bytes)
    }

    fn after(args: &[&str]) -> Result<Settings> {
        let mut settings = settings();
        settings.apply(&Change::parse(args)?)?;
        Ok(settings)
    }

    fn shown(args: &[&str]) -> String {
        after(args).unwrap().to_string()
    }

    #[test]
    fn what_is_not_named_stays() {
        assert_eq!(
            shown(&[]),
            "wave rainbow --brightness 4 --speed 3 --direction right"
        );
        assert_eq!(
            shown(&["-s", "5", "-d", "up", "-b", "1"]),
            "wave rainbow --brightness 1 --speed 5 --direction up"
        );
        assert_eq!(
            shown(&["#00aaFF"]),
            "wave 00aaff --brightness 4 --speed 3 --direction right"
        );
    }

    #[test]
    fn only_the_light_changes() {
        let (old, new) = (settings(), after(&["solid", "blue", "-b", "2"]).unwrap());
        let changed: Vec<_> = (0..LENGTH).filter(|i| old.0[*i] != new.0[*i]).collect();
        // This is what was tried on the keyboard.
        assert_eq!(changed, [9, 15, 43, 59, 75]);
        assert_eq!([9, 15, 43, 59, 75].map(|i| new.0[i]), [5, 2, 0, 0, 255]);
        assert_eq!(after(&["breathing"]).unwrap().0[LAST_COLOR], 0);
    }

    #[test]
    fn color_leaves_an_effect_without_one() {
        let mut settings = after(&["spiral", "-d", "clockwise"]).unwrap();
        settings.apply(&Change::parse(&["red"]).unwrap()).unwrap();
        assert_eq!(settings.to_string(), "solid ff0000 --brightness 4");
        assert!(after(&["spiral", "red"]).is_err());
        assert!(after(&["solid", "rainbow"]).is_err());
    }

    #[test]
    fn off_and_on() {
        let mut settings = after(&["solid", "off"]).unwrap();
        assert_eq!(settings.to_string(), "solid ff0000 --brightness 0");
        settings.apply(&Change::parse(&["on"]).unwrap()).unwrap();
        assert_eq!(settings.to_string(), "solid ff0000 --brightness 4");
        // On is no reason to change what is on already.
        assert_eq!(after(&["-b", "2", "on"]).unwrap().0[BRIGHTNESS], 2);
    }

    #[test]
    fn own_colors_need_an_effect() {
        let mut settings = settings();
        settings.0[EFFECT] = 14;
        settings.0[OWN_COLORS] = 1;
        assert_eq!(settings.to_string(), "a color for each key");
        assert!(settings.apply(&Change::parse(&["off"]).unwrap()).is_err());
        settings.apply(&Change::parse(&["wave"]).unwrap()).unwrap();
        assert_eq!(settings.0[OWN_COLORS], 0);
    }

    #[test]
    fn effects_differ_in_what_they_have() {
        for args in [
            &["solid", "-s", "3"][..],
            &["-d", "clockwise"],
            &["rain", "-d", "left"],
            &["pulse"],
        ] {
            assert!(after(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn finds_the_right_interface() {
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str, id: &str, descriptor: &[u8]| {
            let device = dir.path().join(name).join("device");
            fs::create_dir_all(&device).unwrap();
            let about = format!("DRIVER=hid-generic\nHID_ID=0003{id}\nHID_UNIQ=\n");
            fs::write(device.join("uevent"), about).unwrap();
            fs::write(device.join("report_descriptor"), descriptor).unwrap();
        };
        add("hidraw0", ":0000046D:0000C547", &[0x06, 0x01, 0xff, 9]);
        add("hidraw1", DEVICE, &[0x05, 0x01, 0x09]);
        assert_eq!(find(dir.path()).unwrap(), None);
        add("hidraw3", DEVICE, &[0x06, 0x01, 0xff, 9]);
        assert_eq!(find(dir.path()).unwrap(), Some("/dev/hidraw3".into()));
    }
}
