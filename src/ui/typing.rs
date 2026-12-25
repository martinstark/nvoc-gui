//! When a click into an input selects everything, so that typing replaces the value: if the user
//! was not in this input before, or did nothing in it since the app changed what it holds.

use std::ops::Range;

use crate::state::Field;

#[derive(Default)]
pub(super) struct Typing {
    /// Where the mouse button went down, until it is up, and whether that selects everything.
    press: Option<(Field, bool)>,
    /// The input that has the focus and holds what the app put there, and its selection then.
    fresh: Option<(Field, Range<usize>)>,
    /// Whether only the window lost the focus, and the input gets it back with the window.
    away: bool,
}

impl Typing {
    pub(super) fn blur(&mut self, away: bool) {
        self.away = away;
    }

    /// Returns whether the user came to this input, and not just back to the window.
    pub(super) fn focus(&mut self) -> bool {
        let back = std::mem::take(&mut self.away);
        if !back {
            self.fresh = None;
        }
        !back
    }

    /// `selection` is the one before the click, if the input has the focus.
    pub(super) fn press(&mut self, field: Field, selection: Option<Range<usize>>) {
        let fresh = self.fresh.take();
        let all = selection.is_none_or(|range| fresh == Some((field, range)));
        self.press = Some((field, all));
    }

    /// Returns the input that the click has to select everything in.
    pub(super) fn release(&mut self) -> Option<Field> {
        self.press.take().filter(|(_, all)| *all).map(|(field, _)| field)
    }

    /// The user changed the text.
    pub(super) fn typed(&mut self) {
        self.fresh = None;
    }

    /// The app replaced the text of the input with the focus, or it is no edit any more.
    pub(super) fn renew(&mut self, field: Field, selection: Range<usize>) {
        self.fresh = Some((field, selection));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CORE: Field = Field::Core;

    fn click(typing: &mut Typing, field: Field, selection: Option<Range<usize>>) -> bool {
        typing.press(field, selection);
        let all = typing.release();
        assert!(all.is_none_or(|f| f == field));
        assert_eq!(typing.release(), None);
        all.is_some()
    }

    #[test]
    fn the_first_click_selects_and_the_next_one_places_the_cursor() {
        let mut typing = Typing::default();
        assert!(click(&mut typing, CORE, None));
        assert!(!click(&mut typing, CORE, Some(0..3)));
        typing.typed();
        assert!(!click(&mut typing, CORE, Some(2..2)));
        assert!(click(&mut typing, Field::Memory, None));
    }

    #[test]
    fn a_click_selects_again_once_the_app_changed_the_value() {
        let mut typing = Typing::default();
        assert!(click(&mut typing, CORE, None));
        typing.typed();
        typing.renew(CORE, 3..3);
        assert!(click(&mut typing, CORE, Some(3..3)));
        // Only once.
        assert!(!click(&mut typing, CORE, Some(3..3)));

        // The user typed, moved the cursor, or came to another input since.
        typing.renew(CORE, 3..3);
        typing.typed();
        assert!(!click(&mut typing, CORE, Some(3..3)));
        typing.renew(CORE, 3..3);
        assert!(!click(&mut typing, CORE, Some(2..2)));
        typing.renew(CORE, 3..3);
        assert!(!click(&mut typing, Field::Memory, Some(3..3)));
        typing.renew(CORE, 3..3);
        assert!(typing.focus());
        assert!(!click(&mut typing, CORE, Some(3..3)));
    }

    #[test]
    fn coming_back_to_the_window_changes_nothing() {
        let mut typing = Typing::default();
        typing.renew(CORE, 0..3);
        typing.blur(true);
        assert!(!typing.focus());
        assert!(click(&mut typing, CORE, Some(0..3)));
        typing.blur(false);
        assert!(typing.focus());
    }
}
