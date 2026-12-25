//! What to say about the settings of the app. They change nothing else here.

use super::{Monitor, Severity, experimental::NAME, text::sentence};
use crate::{
    files::Error,
    settings::{Edit, Trouble, UiScale},
};

impl Monitor {
    pub fn settings_unread(&mut self, trouble: &Trouble) {
        let usual = UiScale::default();
        let (title, detail) = match trouble {
            Trouble::File(error) => (
                "The settings cannot be read",
                format!(
                    "{} The file is left as it is, so the UI scale starts at {usual}, {NAME} is \
                     off, and changes are not saved.",
                    sentence(&error.to_string()),
                ),
            ),
            Trouble::Scale { path, percent } => (
                "The saved UI scale is not used",
                format!(
                    "{}: {percent}% is not one of the steps in the menu. The UI scale is {usual}.",
                    path.display(),
                ),
            ),
        };
        self.post_app(Severity::Warning, title, detail);
    }

    pub fn settings_unsaved(&mut self, edit: Edit, error: &Error) {
        let on = |on| if on { "on" } else { "off" };
        let (what, now) = match (edit.scale, edit.experimental) {
            (Some(scale), None) => ("The UI scale was", format!("It stays at {scale}")),
            (None, Some(now)) => {
                ("The setting for Experimental OC was", format!("It stays {}", on(now)))
            }
            (Some(scale), Some(now)) => (
                "The settings were",
                format!("The UI scale stays at {scale} and {NAME} stays {}", on(now)),
            ),
            (None, None) => return,
        };
        let why = sentence(&error.to_string());
        let detail = format!("{why} {now} only until this window is closed.");
        self.post_app(Severity::Warning, &format!("{what} not saved"), detail);
    }
}
