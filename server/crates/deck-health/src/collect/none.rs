//! A system that is not measured.

use std::net::IpAddr;
use std::path::Path;

use super::{Free, Got, Look, Nets};
use crate::wire::Cap;

#[derive(Default)]
pub(super) struct Source {}

impl Source {
    pub(super) fn look(&mut self, _route: Option<IpAddr>) -> Look {
        Look::none(Cap::Unsupported)
    }
}

pub(super) fn space(_folder: &Path) -> Got<Free> {
    Err(Cap::Unsupported)
}

pub(super) fn nets(_route: Option<IpAddr>) -> Got<Nets> {
    Err(Cap::Unsupported)
}
