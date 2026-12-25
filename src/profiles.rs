//! Saved settings, one file per GPU. Knows nothing about what a card allows.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    files::{self, Contents},
    nvoc::Target,
};

/// In characters.
const MAX_NAME: usize = 64;

/// What a profile is called. Only ever shown, never part of a path or command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Name(String);

impl Name {
    pub fn new(text: &str) -> Result<Self, &'static str> {
        let name = text.trim();
        // Line breaks, and marks that change the direction of the text around the name.
        let harmful = |c: char| {
            c.is_control()
                || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        };
        // Some of these belong into emoji, but alone they show nothing.
        let invisible = |c: char| {
            c.is_whitespace() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}')
        };
        if name.chars().all(invisible) {
            Err("Enter a name")
        } else if name.chars().any(harmful) {
            Err("This name contains characters that cannot be shown")
        } else if name.chars().count() > MAX_NAME {
            Err("This name is too long. It can have 64 characters")
        } else {
            Ok(Self(name.into()))
        }
    }
}

impl TryFrom<String> for Name {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::new(&text)
    }
}

impl From<Name> for String {
    fn from(name: Name) -> Self {
        name.0
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clocks {
    pub min_mhz: i64,
    pub max_mhz: i64,
}

/// Any whole numbers. Whether a card takes them is checked once they are in the controls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Values {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_offset_mhz: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_offset_mhz: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power_limit_percent: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock_lock: Option<Clocks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xbar_offset_mhz: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xbar_voltage_mv: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sys_offset_mhz: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sys_voltage_mv: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: Name,
    pub settings: Values,
}

/// Unknown fields are an error: a value that is not understood must not get lost or be ignored.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shelf {
    schema: u64,
    profiles: Vec<Profile>,
}

impl Shelf {
    fn new(profiles: Vec<Profile>) -> Self {
        Self { schema: Self::SCHEMA, profiles }
    }
}

impl Contents for Shelf {
    const SCHEMA: u64 = 1;
    const NAME: &str = "list of profiles";

    fn check(&self) -> Result<(), String> {
        let named = |p: &Profile| self.profiles.iter().filter(|o| o.name == p.name).count();
        match self.profiles.iter().find(|p| named(p) > 1) {
            Some(twice) => Err(format!("Two profiles have the name “{}”", twice.name)),
            None => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Only under a name that is free.
    Save(Profile),
    Replace(Profile),
    Rename(Name, Name),
    Delete(Name),
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// Another profile has this name.
    Taken,
    /// There is no such profile any more.
    Missing,
    File(files::Error),
}

impl From<files::Error> for Error {
    fn from(error: files::Error) -> Self {
        Self::File(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Taken => write!(f, "There already is a profile with this name"),
            Self::Missing => write!(f, "This profile does not exist any more"),
            Self::File(error) => error.fmt(f),
        }
    }
}

/// Every call here may block.
#[derive(Debug, Clone)]
pub struct Store {
    dir: Option<PathBuf>,
}

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }

    /// With the config directory of this app.
    pub fn within(config: Option<&Path>) -> Self {
        Self::new(config.map(|c| c.join("profiles")))
    }

    /// A target is all that ever becomes a file name.
    fn file(&self, gpu: &Target) -> Result<PathBuf, Error> {
        let dir = self.dir.as_deref().ok_or(files::Error::NoHome)?;
        Ok(dir.join(format!("{}.json", gpu.uuid())))
    }

    pub fn list(&self, gpu: &Target) -> Result<Vec<Profile>, Error> {
        let shelf: Option<Shelf> = files::read(&self.file(gpu)?)?;
        Ok(shelf.map(|s| s.profiles).unwrap_or_default())
    }

    pub fn change(&self, gpu: &Target, edit: &Edit) -> Result<(), Error> {
        files::change(&self.file(gpu)?, |shelf: Option<Shelf>| {
            let mut profiles = shelf.map(|s| s.profiles).unwrap_or_default();
            edit.make(&mut profiles)?;
            Ok(Shelf::new(profiles))
        })
    }
}

impl Edit {
    fn make(&self, profiles: &mut Vec<Profile>) -> Result<(), Error> {
        let find = |name: &Name| profiles.iter().position(|p| p.name == *name);
        match self {
            Self::Save(profile) | Self::Replace(profile) => match find(&profile.name) {
                None => profiles.push(profile.clone()),
                Some(i) if matches!(self, Self::Replace(_)) => profiles[i] = profile.clone(),
                Some(_) => return Err(Error::Taken),
            },
            Self::Rename(from, to) => {
                let i = find(from).ok_or(Error::Missing)?;
                if find(to).is_some_and(|other| other != i) {
                    return Err(Error::Taken);
                }
                profiles[i].name = to.clone();
            }
            Self::Delete(name) => {
                profiles.remove(find(name).ok_or(Error::Missing)?);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
