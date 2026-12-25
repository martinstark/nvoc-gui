//! What to say about the settings of the app. They change nothing else here.

use super::{Message, Monitor, Severity, log::What, text::sentence};
use crate::{
    files::Error,
    settings::{Trouble, UiScale},
};

impl Monitor {
    pub fn settings_unread(&mut self, trouble: &Trouble) {
        let usual = UiScale::default();
        let (title, detail) = match trouble {
            Trouble::File(error) => (
                "The settings cannot be read",
                format!(
                    "{} The file is left as it is, so the UI scale starts at {usual}, and a new one \
                     is not saved.",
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
        self.post_app(title, detail);
    }

    pub fn scale_unsaved(&mut self, scale: UiScale, error: &Error) {
        let why = sentence(&error.to_string());
        let detail = format!("{why} It stays at {scale} only until this window is closed.");
        self.post_app("The UI scale was not saved", detail);
    }

    fn post_app(&mut self, title: &str, detail: String) {
        let message = Message::new(Severity::Warning, title, detail);
        self.post(None, String::new(), What::App(message));
    }
}
