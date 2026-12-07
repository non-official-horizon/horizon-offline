use std::sync::atomic::{AtomicU8, Ordering};

/// Committing competes atomically with cancellation.
#[derive(Default)]
pub struct Attempt(AtomicU8);

impl Attempt {
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn committing(&self) -> bool {
        self.0.load(Ordering::Acquire) == 2
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) == 1
    }

    pub(crate) fn commit(&self) -> bool {
        self.0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Provider {
    Ely,
    Microsoft,
}

impl Provider {
    pub fn cancelled(self) -> crate::Error {
        match self {
            Self::Ely => crate::Error::Ely(crate::ely::Error::Cancelled),
            Self::Microsoft => crate::Error::Microsoft(crate::microsoft::Error::Cancelled),
        }
    }
}
