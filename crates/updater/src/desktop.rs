//! Profile-scoped adapter for the signed desktop update channel.
use campfire_application::updates::{Backend, Channel, Failure, InstallerWaiting, Offer};
use std::path::{Path, PathBuf};

pub struct PortableUpdater {
    root: PathBuf,
    channel: Channel,
}
impl PortableUpdater {
    pub fn new(root: PathBuf, channel: Channel) -> Self {
        Self { root, channel }
    }
}

impl Backend for PortableUpdater {
    fn channel(&self) -> Channel {
        self.channel
    }
    fn publisher_pinned(&self) -> bool {
        crate::install::publisher_is_pinned(&self.root)
    }
    fn pin(&self, key: &Path) -> Result<(), Failure> {
        crate::install::pin_publisher(&self.root, key).map_err(Into::into)
    }
    #[cfg(windows)]
    fn check(&self, automatic: bool) -> Result<Option<Offer>, Failure> {
        Ok(
            crate::github::check_latest(&self.root, automatic)?.map(|release| Offer {
                sequence: release.release.sequence,
                manifest: release.manifest,
            }),
        )
    }
    #[cfg(windows)]
    fn download(&self, offer: &Offer) -> Result<PathBuf, Failure> {
        let release = crate::install::github_manifest(&self.root, &offer.manifest)?;
        if release.sequence != offer.sequence {
            return Err("update selection changed".into());
        }
        Ok(crate::github::download(
            &self.root,
            &crate::github::GithubRelease {
                release,
                manifest: offer.manifest.clone(),
            },
        )?)
    }
    #[cfg(not(windows))]
    fn check(&self, _: bool) -> Result<Option<Offer>, Failure> {
        Err("no official update channel for this platform".into())
    }
    #[cfg(not(windows))]
    fn download(&self, _: &Offer) -> Result<PathBuf, Failure> {
        Err("no official update channel for this platform".into())
    }
    fn launch(&self, manifest: &Path) -> Result<InstallerWaiting, Failure> {
        let release = crate::install::checked_release(&self.root, manifest)?;
        Ok(crate::install::launch_installer(
            &self.root, manifest, &release,
        )?)
    }
}
