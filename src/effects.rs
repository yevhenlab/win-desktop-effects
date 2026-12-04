use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use crate::parameters::Parameter;
use windows::{Win32::Foundation::E_FAIL, core::Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Shader,
    Image,
    Aurora,
    Jellyfish,
    Fire,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effect {
    pub name: String,
    pub description: Option<String>,
    pub folder: PathBuf,
    pub kind: EffectKind,
    pub generation: u64,
    pub parameters: Vec<Parameter>,
}

pub fn root() -> io::Result<PathBuf> {
    let executable = env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| io::Error::other("Cannot locate the executable folder."))?;
    if ["effects", "effect-samples", "widgets"]
        .iter()
        .any(|folder| directory.join(folder).is_dir())
    {
        return Ok(directory.into());
    }
    // Cargo places development executables under target, beside the source assets.
    if let Some(project) = directory.ancestors().find_map(|ancestor| {
        let project = ancestor.parent()?;
        (ancestor.file_name()? == "target" && project.join("Cargo.toml").is_file())
            .then_some(project)
    }) {
        return Ok(project.into());
    }
    Ok(directory.into())
}

pub fn scan(root: &Path, generation: u64) -> (Vec<Effect>, Vec<String>) {
    let mut effects = Vec::new();
    let mut messages = Vec::new();
    for directory in [root.join("effects"), root.join("effect-samples")] {
        for folder in asset_folders(&directory, &mut messages) {
            match Effect::load(folder, generation) {
                Ok(effect) => effects.push(effect),
                Err(error) => messages.push(error),
            }
        }
    }
    (effects, messages)
}

pub(crate) fn asset_folders(directory: &Path, messages: &mut Vec<String>) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    match fs::read_dir(directory) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry) if entry.path().is_dir() => folders.push(entry.path()),
                    Ok(_) => {}
                    Err(error) => messages.push(format!("{}: {error}", directory.display())),
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => messages.push(format!("{}: {error}", directory.display())),
    }
    folders.sort();
    folders
}

pub(crate) fn manifest_entries(text: &str) -> impl Iterator<Item = Option<(&str, &str)>> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(['#', ';']))
        .map(|line| {
            line.split_once('=')
                .map(|(key, value)| (key.trim(), value.trim()))
        })
}

impl Effect {
    fn load(folder: PathBuf, generation: u64) -> Result<Self, String> {
        let manifest = folder.join("effect.ini");
        let invalid = |message: &str| format!("{}: {message}", manifest.display());
        let text = fs::read_to_string(&manifest).map_err(|error| invalid(&error.to_string()))?;
        let mut name = None;
        let mut description = None;
        let mut kind = EffectKind::Shader;
        let mut parameters = Vec::new();
        for entry in manifest_entries(&text) {
            let (key, value) = entry.ok_or_else(|| invalid("Expected key=value."))?;
            match (key, value) {
                ("name", value) if !value.is_empty() && !value.contains('\0') => {
                    name = Some(value.to_owned())
                }
                ("description", value) => {
                    description = (!value.is_empty()).then(|| value.to_owned())
                }
                ("renderer", "shader") => kind = EffectKind::Shader,
                ("renderer", "image") => kind = EffectKind::Image,
                ("renderer", "aurora") => kind = EffectKind::Aurora,
                ("renderer", "jellyfish") => kind = EffectKind::Jellyfish,
                ("renderer", "fire") => kind = EffectKind::Fire,
                ("renderer", _) => return Err(invalid("Unknown renderer.")),
                (key, value) if key.starts_with("param.") => {
                    Parameter::add(&mut parameters, &key[6..], value)
                        .map_err(|error| invalid(&error))?
                }
                _ => {
                    return Err(invalid(
                        "Expected name, description, renderer, or param.<id>.",
                    ));
                }
            }
        }
        Ok(Self {
            name: name.ok_or_else(|| invalid("A name is required."))?,
            description,
            folder,
            kind,
            generation,
            parameters,
        })
    }

    pub fn read(&self, file: &str) -> windows::core::Result<Vec<u8>> {
        let path = self.folder.join(file);
        fs::read(&path).map_err(|error| Error::new(E_FAIL, format!("{}: {error}", path.display())))
    }
}
