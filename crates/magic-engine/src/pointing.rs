//! Words in a card's text point at something: "it", "that much", "enchanted creature". When there
//! is nothing there, the game goes on without, as it should when that thing is gone. But when it
//! happens every time, the card was read wrong. `every-card` (magic-cli) lists where it does.

use std::cell::RefCell;
use std::collections::BTreeSet;

thread_local! {
    static AT_NOTHING: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
}

pub(crate) fn at_nothing(what: &'static str) {
    AT_NOTHING.with_borrow_mut(|n| n.insert(what));
}

/// What pointed at nothing on this thread since the last time this was asked.
pub fn take() -> BTreeSet<&'static str> {
    AT_NOTHING.take()
}
