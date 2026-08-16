#[cfg(test)]
use std::convert::TryFrom;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RequestId(u64);

impl RequestId {
    pub(crate) fn from_parts(slot: u32, generation: u32) -> Self {
        Self((u64::from(generation) << 32) | u64::from(slot))
    }

    pub(crate) fn slot(self) -> u32 {
        self.0 as u32
    }

    pub(crate) fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    #[cfg(test)]
    pub(crate) fn new(slot: u64) -> Self {
        Self::from_parts(u32::try_from(slot).expect("test request slot fits u32"), 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_slot_and_generation_without_aliasing() {
        let first = RequestId::from_parts(7, 1);
        let reused = RequestId::from_parts(7, 2);

        assert_eq!(first.slot(), 7);
        assert_eq!(first.generation(), 1);
        assert_ne!(first, reused);
    }
}
