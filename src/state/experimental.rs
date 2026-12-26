//! The XBAR and SYS settings, which are only there if the user wants them.

use super::{
    EXPERIMENTAL, Field, Message, Monitor, Row, Severity, Support, VOLTAGES, edit, log::What,
};

pub const NAME: &str = "Experimental OC";

const VOLTS: [Field; 2] = [Field::XbarVolts, Field::SysVolts];

/// Why a field is not shown.
pub(super) fn is_off() -> String {
    format!("{NAME} is off")
}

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

    /// Without this, nvoc may still reset them, but it does not say what it can write.
    pub(super) fn lacks_voltages(&self) -> bool {
        self.lacks_experimental() || matches!(&self.support, Support::Known(c) if !c.has(VOLTAGES))
    }

    /// Why a field is not shown, if it is not.
    pub(super) fn why_hidden(&self, field: Field) -> Option<String> {
        let lacks =
            if field.is_voltage() { self.lacks_voltages() } else { self.lacks_experimental() };
        match field.is_experimental() {
            true if !self.experimental => Some(is_off()),
            true if lacks => Some("this nvoc lacks support".into()),
            _ => None,
        }
    }

    pub(super) fn shows(&self, field: Field) -> bool {
        self.why_hidden(field).is_none()
    }

    pub fn rows(&self) -> Vec<Row> {
        let shown = |row: &Row| match *row {
            Row::Slider(field) => self.shows(field),
            Row::Clocks => true,
        };
        Row::ALL.into_iter().filter(shown).collect()
    }

    /// How far the voltages can go, if this GPU says so.
    fn voltage_limits(&self) -> String {
        let gpu = self.gpu();
        let range = |field: Field| gpu.and_then(|gpu| field.range(gpu));
        let [xbar, sys] = VOLTS.map(range);
        match xbar.clone().or(sys.clone()).filter(|r| sys.is_none_or(|sys| sys == *r)) {
            Some(r) if *r.start() == -r.end() => format!(" to ±{} mV", r.end()),
            _ => String::new(),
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
            let mut detail = String::from(
                "XBAR and SYS use an undocumented NVIDIA interface that a driver update can break.",
            );
            let writable = |gpu| VOLTS.iter().any(|f| f.is_known(gpu));
            if self.shows(Field::XbarVolts) && self.gpu().is_none_or(writable) {
                detail += &format!(
                    " nvoc limits the voltages{}, and their real effect is not verified.",
                    self.voltage_limits()
                );
            }
            self.post_app(Severity::Warning, &format!("{NAME} is on"), detail);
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
                "The XBAR and SYS settings are not shown. Update nvoc to change them.".into(),
            );
        }
    }

    pub(super) fn post_app(&mut self, severity: Severity, title: &str, detail: String) {
        let message = Message::new(severity, title, detail);
        self.post(None, String::new(), What::App(message));
    }
}
