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

    /// The next one, unless this is the last.
    pub fn step(self, up: bool) -> Option<Self> {
        Self::new(if up { self.0 + Self::STEP } else { self.0 - Self::STEP })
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

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Settings {
    pub scale: UiScale,
    /// Whether XBAR and SYS can be changed.
    pub experimental: bool,
}

/// What is to be saved. The rest stays as it is in the file, where another window may have
/// changed it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Edit {
    pub scale: Option<UiScale>,
    pub experimental: Option<bool>,
}

impl Edit {
    /// Both, where `self` is the newer one.
    pub fn over(self, older: Self) -> Self {
        Self {
            scale: self.scale.or(older.scale),
            experimental: self.experimental.or(older.experimental),
        }
    }
}

/// Unknown fields are an error, so that a later version does not lose them.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    schema: u64,
    ui_scale_percent: Option<i64>,
    /// Missing while it is off, so that an older version can read the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    experimental_oc: Option<bool>,
}

impl Contents for Saved {
    const SCHEMA: u64 = 1;
    const NAME: &str = "settings file";
}

/// What is wrong with the file.
#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// The file cannot be used, and is left as it is.
    File(Error),
    /// Only this value is wrong. The next change of it replaces it.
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

    /// What cannot be used is as if it was not there.
    pub fn load(&self) -> (Settings, Option<Trouble>) {
        let Some(path) = &self.path else { return Default::default() };
        let saved: Option<Saved> = match files::read(path) {
            Ok(saved) => saved,
            Err(e) => return (Settings::default(), Some(Trouble::File(e))),
        };
        let Some(Saved { ui_scale_percent, experimental_oc, .. }) = saved else {
            return Default::default();
        };
        let scale = ui_scale_percent.map(|percent| {
            UiScale::new(percent).ok_or_else(|| Trouble::Scale { path: path.clone(), percent })
        });
        let (scale, trouble) = match scale.transpose() {
            Ok(scale) => (scale.unwrap_or_default(), None),
            Err(trouble) => (UiScale::default(), Some(trouble)),
        };
        (Settings { scale, experimental: experimental_oc.unwrap_or_default() }, trouble)
    }

    pub fn save(&self, edit: Edit) -> Result<(), Error> {
        let path = self.path.as_deref().ok_or(Error::NoHome)?;
        files::change(path, |saved: Option<Saved>| {
            let (scale, experimental) =
                saved.map(|s| (s.ui_scale_percent, s.experimental_oc)).unwrap_or_default();
            Ok(Saved {
                schema: Saved::SCHEMA,
                ui_scale_percent: edit.scale.map(|s| s.0).or(scale),
                experimental_oc: edit.experimental.or(experimental).filter(|&on| on),
            })
        })
    }
}

#[cfg(test)]
mod tests;
