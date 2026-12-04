use std::{
    fs,
    path::{Path, PathBuf},
};

use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::{
    effects::{asset_folders, manifest_entries},
    parameters::Parameter,
};

#[derive(Clone, Copy)]
enum Anchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone)]
pub struct Widget {
    pub folder: PathBuf,
    pub name: String,
    pub enabled_by_default: bool,
    pub parameters: Vec<Parameter>,
    anchor: Anchor,
    size: [u32; 2],
    offset: [u32; 2],
}

pub fn scan(root: &Path) -> (Vec<Widget>, Vec<String>) {
    let mut widgets = Vec::new();
    let mut messages = Vec::new();
    for folder in asset_folders(&root.join("widgets"), &mut messages) {
        match Widget::load(folder) {
            Ok(widget) => widgets.push(widget),
            Err(error) => messages.push(error),
        }
    }
    (widgets, messages)
}

impl Widget {
    fn load(folder: PathBuf) -> Result<Self, String> {
        let manifest = folder.join("widget.ini");
        let invalid = |message: &str| format!("{}: {message}", manifest.display());
        let text = fs::read_to_string(&manifest).map_err(|error| invalid(&error.to_string()))?;
        let mut name = None;
        let mut anchor = Anchor::TopRight;
        let mut size = [320, 108];
        let mut offset = [24, 24];
        let mut enabled = true;
        let mut parameters = Vec::new();
        let number = |value: &str| {
            value
                .parse::<u32>()
                .map_err(|_| invalid("Expected a nonnegative integer."))
        };
        for entry in manifest_entries(&text) {
            let (key, value) = entry.ok_or_else(|| invalid("Expected key=value."))?;
            match (key, value) {
                ("name", value) if !value.is_empty() && !value.contains('\0') => {
                    name = Some(value.to_owned())
                }
                ("anchor", "top-left") => anchor = Anchor::TopLeft,
                ("anchor", "top-right") => anchor = Anchor::TopRight,
                ("anchor", "bottom-left") => anchor = Anchor::BottomLeft,
                ("anchor", "bottom-right") => anchor = Anchor::BottomRight,
                ("anchor", _) => return Err(invalid("Expected a corner for anchor.")),
                ("width", value) => size[0] = number(value)?,
                ("height", value) => size[1] = number(value)?,
                ("offset_x", value) => offset[0] = number(value)?,
                ("offset_y", value) => offset[1] = number(value)?,
                ("enabled", "true") => enabled = true,
                ("enabled", "false") => enabled = false,
                ("enabled", _) => return Err(invalid("Enabled must be true or false.")),
                (key, value) if key.starts_with("param.") => {
                    Parameter::add(&mut parameters, &key[6..], value)
                        .map_err(|error| invalid(&error))?
                }
                _ => return Err(invalid(&format!("Invalid setting {key}."))),
            }
        }
        if size.contains(&0) {
            return Err(invalid("Width and height must be positive."));
        }
        let name = name.ok_or_else(|| invalid("A name is required."))?;
        Ok(Self {
            folder,
            name,
            enabled_by_default: enabled,
            parameters,
            anchor,
            size,
            offset,
        })
    }

    pub fn bounds(&self, [width, height]: [f32; 2], dpi_scale: f32) -> [f32; 4] {
        let [w, h] = self.size.map(|value| value as f32 * dpi_scale);
        let fit = (width / w).min(height / h).min(1.0);
        let [w, h] = [(w * fit).round().max(1.0), (h * fit).round().max(1.0)];
        let [dx, dy] = self.offset.map(|value| (value as f32 * dpi_scale).round());
        let x = dx.min(width - w);
        let y = dy.min(height - h);
        let x = match self.anchor {
            Anchor::TopLeft | Anchor::BottomLeft => x,
            Anchor::TopRight | Anchor::BottomRight => width - w - x,
        };
        let y = match self.anchor {
            Anchor::TopLeft | Anchor::TopRight => y,
            Anchor::BottomLeft | Anchor::BottomRight => height - h - y,
        };
        [x, y, w, h]
    }
}

pub fn local_time() -> [u32; 4] {
    let time = unsafe { GetLocalTime() };
    [time.wHour, time.wMinute, time.wSecond, time.wMilliseconds].map(u32::from)
}
