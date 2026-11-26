//! Verification, signing, and installation of standalone Campfire releases.

#[cfg(windows)]
mod github;
mod install;
mod package;

pub use install::{remove_installer, run_installer};
pub use package::{create_signing_key, sign_package};

#[cfg(feature = "test-support")]
#[path = "tests.rs"]
mod fixtures;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    pub use super::fixtures::*;
    #[cfg(windows)]
    pub use super::github::fixtures::*;
}
