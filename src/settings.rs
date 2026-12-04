use std::{collections::BTreeMap, fmt, fs, io, num::ParseIntError, path::Path, str::FromStr};

use crate::parameters::Overrides;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectOptions {
    pub speed: u32,
    pub brightness: u32,
    pub saturation: u32,
}

impl Default for EffectOptions {
    fn default() -> Self {
        Self {
            speed: 100,
            brightness: 100,
            saturation: 100,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WidgetOptions {
    pub enabled: bool,
    pub offset: [EdgeOffset; 2],
    pub size: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeOffset {
    Near(u32),
    Far(u32),
}

impl EdgeOffset {
    pub fn nearest(origin: u32, travel: u32) -> Self {
        let remaining = travel.saturating_sub(origin);
        if remaining < origin {
            Self::Far(remaining)
        } else {
            Self::Near(origin)
        }
    }

    fn origin(self, travel: u32) -> u32 {
        match self {
            Self::Near(distance) => distance.min(travel),
            Self::Far(distance) => travel.saturating_sub(distance),
        }
    }
}

impl FromStr for EdgeOffset {
    type Err = ParseIntError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if let Some(distance) = value.strip_prefix(['-', '−']) {
            distance.parse().map(Self::Far)
        } else {
            value.parse().map(Self::Near)
        }
    }
}

impl fmt::Display for EdgeOffset {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Near(distance) => write!(out, "{distance}"),
            Self::Far(distance) => write!(out, "-{distance}"),
        }
    }
}

impl WidgetOptions {
    pub fn from_rect(enabled: bool, [x, y, w, h]: [u32; 4], [width, height]: [u32; 2]) -> Self {
        Self {
            enabled,
            offset: [
                EdgeOffset::nearest(x, width.saturating_sub(w)),
                EdgeOffset::nearest(y, height.saturating_sub(h)),
            ],
            size: [w, h],
        }
    }

    pub fn manifest_default(enabled: bool) -> Self {
        Self {
            enabled,
            offset: [EdgeOffset::Near(0); 2],
            size: [0; 2],
        }
    }

    pub fn fitted(self, [width, height]: [u32; 2]) -> [u32; 4] {
        let [w, h] = self.size;
        let w = w.clamp(1, width.max(1));
        let h = h.clamp(1, height.max(1));
        [
            self.offset[0].origin(width.saturating_sub(w)),
            self.offset[1].origin(height.saturating_sub(h)),
            w,
            h,
        ]
    }
}

#[derive(Clone, Default)]
pub struct ScreenOptions {
    pub enabled: Option<bool>,
    pub effect: String,
    pub effects: BTreeMap<String, EffectOptions>,
    pub widgets: BTreeMap<String, WidgetOptions>,
    pub parameters: BTreeMap<String, Overrides>,
}

#[derive(Clone, Default)]
pub struct Settings {
    pub screens: BTreeMap<String, ScreenOptions>,
}

pub fn asset_id(root: &Path, folder: &Path) -> String {
    folder
        .strip_prefix(root)
        .unwrap_or(folder)
        .to_string_lossy()
        .replace('\\', "/")
}

impl Settings {
    pub fn load(root: &Path) -> io::Result<Self> {
        match fs::read_to_string(root.join("wallpaper-settings.ini")) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let fields: Vec<_> = line.split('\t').collect();
            match fields.as_slice() {
                ["screen", screen, enabled, effect] => {
                    let entry = settings.screens.entry((*screen).into()).or_default();
                    entry.enabled = enabled.parse().ok();
                    entry.effect = (*effect).into();
                }
                ["effect", screen, id, speed, brightness, saturation] => {
                    if let (Ok(speed), Ok(brightness), Ok(saturation)) = (
                        speed.parse::<u32>(),
                        brightness.parse::<u32>(),
                        saturation.parse::<u32>(),
                    ) {
                        settings
                            .screens
                            .entry((*screen).into())
                            .or_default()
                            .effects
                            .insert(
                                (*id).into(),
                                EffectOptions {
                                    speed: speed.clamp(0, 300),
                                    brightness: brightness.min(200),
                                    saturation: saturation.min(200),
                                },
                            );
                    }
                }
                ["widget", screen, id, enabled, x, y, w, h] => {
                    if let (Ok(enabled), Ok(x), Ok(y), Ok(w), Ok(h)) =
                        (enabled.parse(), x.parse(), y.parse(), w.parse(), h.parse())
                    {
                        settings
                            .screens
                            .entry((*screen).into())
                            .or_default()
                            .widgets
                            .insert(
                                (*id).into(),
                                WidgetOptions {
                                    enabled,
                                    offset: [x, y],
                                    size: [w, h].map(|length: u32| length.min(i32::MAX as u32)),
                                },
                            );
                    }
                }
                ["param", screen, id, parameter, value] => {
                    if let Ok(value) = value.parse() {
                        settings
                            .screens
                            .entry((*screen).into())
                            .or_default()
                            .parameters
                            .entry((*id).into())
                            .or_default()
                            .insert((*parameter).into(), value);
                    }
                }
                _ => {}
            }
        }
        settings
    }

    fn encode(&self) -> String {
        use std::fmt::Write;
        let mut text = String::from("# Live Wallpaper settings v2 (tab-separated)\n");
        for (screen, settings) in &self.screens {
            let enabled = settings
                .enabled
                .map_or("", |enabled| if enabled { "true" } else { "false" });
            let _ = writeln!(text, "screen\t{screen}\t{enabled}\t{}", settings.effect);
            for (
                id,
                EffectOptions {
                    speed,
                    brightness,
                    saturation,
                },
            ) in &settings.effects
            {
                let _ = writeln!(
                    text,
                    "effect\t{screen}\t{id}\t{speed}\t{brightness}\t{saturation}"
                );
            }
            for (
                id,
                WidgetOptions {
                    enabled,
                    offset: [x, y],
                    size: [w, h],
                },
            ) in &settings.widgets
            {
                let _ = writeln!(
                    text,
                    "widget\t{screen}\t{id}\t{enabled}\t{x}\t{y}\t{w}\t{h}"
                );
            }
            for (id, parameters) in &settings.parameters {
                for (parameter, value) in parameters {
                    let _ = writeln!(text, "param\t{screen}\t{id}\t{parameter}\t{value}");
                }
            }
        }
        text
    }

    pub fn save(&self, root: &Path) -> io::Result<()> {
        let temporary = root.join(format!(".wallpaper-settings-{}.tmp", std::process::id()));
        fs::write(&temporary, self.encode())?;
        let result = fs::rename(&temporary, root.join("wallpaper-settings.ini"));
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_assignments_and_overrides_round_trip() {
        let config = Settings::parse(concat!(
            "screen\t\\\\.\\DISPLAY1\ttrue\teffects/Waves\n",
            "screen\t\\\\.\\DISPLAY2\tfalse\teffects/Aurora\n",
            "effect\t\\\\.\\DISPLAY2\teffects/Aurora\t75\t123\t90\n",
            "widget\t\\\\.\\DISPLAY1\twidgets/Clock\ttrue\t33\t44\t500\t200\n",
            "widget\t\\\\.\\DISPLAY2\twidgets/Clock\ttrue\t-17\t-0\t500\t200\n",
            "param\t\\\\.\\DISPLAY2\twidgets/Clock\tseconds\t0\n",
        ));
        let text = config.encode();
        assert_eq!(Settings::parse(&text).encode(), text);
        assert_eq!(
            config.screens[r"\\.\DISPLAY2"].effects["effects/Aurora"].speed,
            75
        );
        assert_eq!(
            config.screens[r"\\.\DISPLAY1"].widgets["widgets/Clock"].fitted([300, 210]),
            [0, 10, 300, 200]
        );
        let clock = config.screens[r"\\.\DISPLAY2"].widgets["widgets/Clock"];
        assert_eq!(clock.fitted([2000, 1000]), [1483, 800, 500, 200]);
        assert_eq!(clock.fitted([1000, 600]), [483, 400, 500, 200]);
        assert!(text.contains("\t-17\t-0\t500\t200"));
    }
}
