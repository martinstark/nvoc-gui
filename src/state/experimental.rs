//! The XBAR and SYS offsets, which are only there if the user wants them.

use super::{EXPERIMENTAL, Message, Monitor, Row, Severity, Support, edit, log::What};

pub const NAME: &str = "Experimental OC";

/// The checkbox that shows them.
#[derive(Debug, Clone, PartialEq)]
pub struct Switch {
    pub on: bool,
    /// Whether it can be changed now.
    pub free: bool,
    /// Why not, or why it does nothing.
    pub note: Option<&'static str>,
}

impl Monitor {
    /// As saved.
    pub fn new(experimental: bool) -> Self {
        Self { experimental, ..Self::default() }
    }

    /// Whether they are shown. Nothing about them is ever sent otherwise. Until it is known what
    /// nvoc supports, nothing at all is sent.
    pub(super) fn experimental(&self) -> bool {
        self.experimental && !self.lacks_experimental()
    }

    pub(super) fn lacks_experimental(&self) -> bool {
        match &self.support {
            Support::Known(c) => !EXPERIMENTAL.iter().all(|f| c.has(f)),
            Support::Old => true,
            Support::Unchecked | Support::Failed(_) => false,
        }
    }

    /// Why they are not shown, if they are not.
    pub(super) fn why_hidden(&self) -> Option<String> {
        if !self.experimental {
            Some(format!("{NAME} is off"))
        } else {
            self.lacks_experimental().then(|| "this nvoc lacks support".into())
        }
    }

    pub fn rows(&self) -> &'static [Row] {
        if self.experimental() {
            &Row::ALL
        } else {
            &Row::ALL[..Row::ALL.len() - edit::EXPERIMENTAL.len()]
        }
    }

    pub fn switch(&self) -> Switch {
        let on = self.experimental;
        let unsupported = match &self.support {
            _ if self.lacks_experimental() => Some("Needs a newer nvoc."),
            Support::Unchecked => Some("Checking what this nvoc supports…"),
            Support::Failed(_) => Some("It is not known what this nvoc supports."),
            Support::Old | Support::Known(_) => None,
        };
        let busy = self.work.is_some().then_some("Wait until nvoc is done.");
        // It can always be switched off, whatever nvoc supports.
        Switch {
            on,
            free: busy.is_none() && (on || unsupported.is_none()),
            note: busy.or(unsupported),
        }
    }

    /// Never changes the GPU. Returns whether it was switched.
    pub fn set_experimental(&mut self, on: bool) -> bool {
        let Switch { on: was, free, .. } = self.switch();
        if on == was || !free {
            return false;
        }
        self.experimental = on;
        if on {
            self.post_app(
                Severity::Warning,
                &format!("{NAME} is on"),
                "The XBAR and SYS offsets use an undocumented NVIDIA interface. A driver update can \
                 break it."
                    .into(),
            );
        } else if self.drop_experimental() {
            self.post_app(
                Severity::Info,
                &format!("{NAME} is off"),
                "XBAR and SYS changes that were not applied were dropped. This did not change the \
                 GPU."
                    .into(),
            );
        }
        true
    }

    /// Of every GPU. Returns whether there were any.
    fn drop_experimental(&mut self) -> bool {
        let mut dropped = false;
        for edits in self.edits.values_mut() {
            dropped |= edit::EXPERIMENTAL.iter().any(|&f| edits.has(f));
            edits.drop(&edit::EXPERIMENTAL);
        }
        self.edits.retain(|_, edits| !edits.is_empty());
        self.settle_previews();
        dropped
    }

    /// Says once why the rows are missing although they are wanted.
    pub(super) fn tell_lack(&mut self) {
        if self.experimental && self.lacks_experimental() && !self.lack_told {
            self.lack_told = true;
            self.post_app(
                Severity::Warning,
                &format!("{NAME} is on, but this nvoc does not support it"),
                "The XBAR and SYS offsets are not shown. Update nvoc to change them.".into(),
            );
        }
    }

    pub(super) fn post_app(&mut self, severity: Severity, title: &str, detail: String) {
        let message = Message::new(severity, title, detail);
        self.post(None, String::new(), What::App(message));
    }
}
