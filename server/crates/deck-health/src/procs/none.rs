//! A system whose processes are not looked at.

use super::{Look, Names, Seen};

#[derive(Default)]
pub(super) struct Source {}

impl Source {
    pub(super) fn look(&mut self, _before: &[Seen], _names: &mut Names) -> Option<Look> {
        None
    }
}
