//! In place of `chip.rs` on systems where the Host does not work with the
//! graphics chip: the same names, but there is never such a picture.

use std::convert::Infallible;
use std::sync::Arc;

use crate::MediaError;

/// Never exists here.
pub struct Chip(Infallible);

/// Never exists here.
#[derive(Clone)]
pub struct ChipPicture(Infallible);

impl Chip {
    /// Never called: there is no chip.
    #[must_use]
    pub fn never(&self) -> Infallible {
        self.0
    }
}

impl ChipPicture {
    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        match self.0 {}
    }

    #[must_use]
    pub fn chip(&self) -> &Arc<Chip> {
        match self.0 {}
    }

    pub fn changed_since(&self, _older: &Self) -> Result<Vec<usize>, MediaError> {
        match self.0 {}
    }

    pub fn read(
        &self,
        _boxes: &[(usize, usize, usize, usize)],
    ) -> Result<Vec<Vec<u8>>, MediaError> {
        match self.0 {}
    }

    pub fn pixels(&self) -> Result<Vec<u8>, MediaError> {
        match self.0 {}
    }

    pub fn colours(&self) -> Result<(), MediaError> {
        match self.0 {}
    }
}
