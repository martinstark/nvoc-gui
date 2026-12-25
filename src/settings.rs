//! Settings of the app itself. None of them has to do with a GPU.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::files::{self, Contents, Error};

/// How large everything in the window is, in percent. Only the offered steps exist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiScale(i64);

impl UiScale {
    const STEP: i64 = 10;

    /// From the smallest to the largest.
    pub fn all() -> impl Iterator<Item = Self> {
        (100..=200).step_by(Self::STEP as usize).map(Self)
    }

    fn new(percent: i64) -> Option<Self> {
        Self::all().find(|s| s.0 == percent)
    }

    pub fn factor(self) -> f32 {
        self.0 as f32 / 100.
    }
}

impl Default for UiScale {
    fn default() -> Self {
        Self(100)
    }
}

impl fmt::Display for UiScale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.0)
    }
}

/// Unknown fields are an error, so that a later version does not lose them.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    schema: u64,
    ui_scale_percent: Option<i64>,
}

impl Contents for Saved {
    const SCHEMA: u64 = 1;
    const NAME: &str = "settings file";
}

/// Why the file does not say how large everything should be.
#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// The file cannot be used, and is left as it is.
    File(Error),
    /// Only the value is wrong. The next change replaces it.
    Scale { path: PathBuf, percent: i64 },
}

/// Every call here may block.
#[derive(Debug, Clone)]
pub struct Store {
    path: Option<PathBuf>,
}

impl Store {
    /// With the config directory of this app.
    pub fn within(config: Option<&Path>) -> Self {
        Self { path: config.map(|c| c.join("settings.json")) }
    }

    pub fn load(&self) -> Result<UiScale, Trouble> {
        let Some(path) = &self.path else { return Ok(UiScale::default()) };
        let saved: Option<Saved> = files::read(path).map_err(Trouble::File)?;
        match saved.and_then(|s| s.ui_scale_percent) {
            None => Ok(UiScale::default()),
            Some(percent) => {
                UiScale::new(percent).ok_or_else(|| Trouble::Scale { path: path.clone(), percent })
            }
        }
    }

    pub fn save(&self, scale: UiScale) -> Result<(), Error> {
        let path = self.path.as_deref().ok_or(Error::NoHome)?;
        // Reads the file only to find out whether it may be replaced.
        files::change(path, |_: Option<Saved>| {
            Ok(Saved { schema: Saved::SCHEMA, ui_scale_percent: Some(scale.0) })
        })
    }
}

#[cfg(test)]
mod tests;
