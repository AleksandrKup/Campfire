//! Fixture wiring shared by the fixed Desktop test executable and the actors.

use campfire_application::session::IdentityStore;
use campfire_infrastructure::{profile_keys::PortableIdentityStore, storage::DataPaths};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

type ProfilePaths = fn() -> io::Result<DataPaths>;
type ValidateFixture = fn() -> anyhow::Result<()>;

#[derive(Clone, Copy)]
struct FixtureHost {
    paths: ProfilePaths,
    validate: ValidateFixture,
}

static HOST: OnceLock<FixtureHost> = OnceLock::new();

pub fn install(paths: ProfilePaths, validate: ValidateFixture) {
    let _ = HOST.set(FixtureHost { paths, validate });
}

pub fn fixture_host_installed() -> bool {
    HOST.get().is_some()
}

fn host() -> io::Result<FixtureHost> {
    HOST.get()
        .copied()
        .ok_or_else(|| io::Error::other("The fixed desktop fixture host is required"))
}

pub fn initialize() -> io::Result<DataPaths> {
    (host()?.paths)()
}

pub fn test_fixture_root() -> PathBuf {
    let root = initialize()
        .expect("locate fixed test profile")
        .settings
        .join("Diagnostics/Fixtures");
    std::fs::create_dir_all(&root).expect("create test fixture directory");
    root
}

pub fn validate_ui_fixture_directory() -> anyhow::Result<()> {
    (host()?.validate)()
}

pub(crate) fn identity_store() -> Arc<dyn IdentityStore> {
    Arc::new(PortableIdentityStore)
}

pub use crate::parser_mutations::{MAX_CASE_BYTES, MutationCorpus};
pub use crate::room::loopback_endpoint_builder;

pub(crate) fn load_fixture_key(
    directory: &std::path::Path,
    identity: campfire_application::session::Identity,
) -> anyhow::Result<iroh::SecretKey> {
    let key = PortableIdentityStore
        .load_or_create(directory, identity)
        .map_err(anyhow::Error::from_boxed)?;
    Ok(iroh::SecretKey::from_bytes(&key))
}
