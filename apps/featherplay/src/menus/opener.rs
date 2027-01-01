//! A button opens below its focus target. Rune gives secondary presses a
//! window position, including Menu and Shift+F10 on a focused row.

use crate::State;
use rune::{PointerPress, Tx};

/// `key` is the button. One over a cover doesn't take the focus, which then stays, and
/// goes back to, where it was.
pub(crate) fn button<F: Fn(&mut State) + 'static>(
    key: &str,
    action: F,
) -> impl Fn(&mut State, &mut Tx) + use<F> {
    let key = key.to_owned();
    move |s, tx| {
        action(s);
        let back = tx.focused().unwrap_or(&key).to_owned();
        super::anchor_to(s, tx, Some((key.clone(), back)));
    }
}

/// For a row of a menu, which goes with it: the button of that menu stays.
pub(crate) fn from(
    button: &'static str,
    action: impl Fn(&mut State) + 'static,
) -> impl Fn(&mut State, &mut Tx) {
    move |s, tx| {
        action(s);
        super::anchor_to(s, tx, Some((button.to_owned(), button.to_owned())));
    }
}

/// For a button in a row that is one stop with it. The row has the focus.
pub(crate) fn of_row(
    button: String,
    row: String,
    action: impl Fn(&mut State) + 'static,
) -> impl Fn(&mut State, &mut Tx) {
    move |s, tx| {
        action(s);
        super::anchor_to(s, tx, Some((button.clone(), row.clone())));
    }
}

pub(crate) fn secondary(
    action: impl Fn(&mut State) + Clone + 'static,
) -> impl Fn(&mut State, PointerPress, &mut Tx) {
    move |s, at, tx| {
        if tx.by_keys() && tx.focus_within("page-content") {
            let action = action.clone();
            crate::ui::parts::menu::focused(tx, &crate::scene::list(s), None, move |s, tx, _| {
                action(s);
                super::anchor(s, tx);
            });
            return;
        }
        action(s);
        super::anchor_at(s, tx, at);
    }
}
