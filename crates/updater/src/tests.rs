use super::{
    install::{PREVIOUS_EXECUTABLE, apply, checked_release, pin_publisher},
    package::{EXECUTABLE_NAME, create_signing_key, sign_distribution},
};
use campfire_infrastructure::random_id;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs,
    path::{Path, PathBuf},
};

struct UpdateFixture {
    root: PathBuf,
    install: PathBuf,
    download: PathBuf,
    manifest: PathBuf,
    signing_key: PathBuf,
}

impl UpdateFixture {
    fn new(data_root: &Path) -> anyhow::Result<Self> {
        let root = data_root.join(format!("update-test-{}", random_id()));
        let install = root.join("Installed");
        let download = root.join("Downloaded");
        let fixture = Self {
            manifest: download.join("Campfire.update.json"),
            signing_key: root.join("publisher.key"),
            root,
            install,
            download,
        };
        fs::create_dir_all(&fixture.install)?;
        fs::create_dir_all(&fixture.download)?;
        fs::write(fixture.executable(), sample_executable(1))?;
        create_signing_key(&fixture.signing_key)?;
        pin_publisher(&fixture.data(), &fixture.signing_key.with_extension("pub"))?;
        Ok(fixture)
    }

    fn executable(&self) -> PathBuf {
        self.install.join(EXECUTABLE_NAME)
    }

    fn data(&self) -> PathBuf {
        self.install.join("DataCampfire")
    }

    fn publish(&self, sequence: u64, payload: u8) -> anyhow::Result<String> {
        fs::write(
            self.download.join(EXECUTABLE_NAME),
            sample_executable(payload),
        )?;
        sign_distribution(&self.download, sequence, &self.signing_key)?;
        checked_release(&self.data(), &self.manifest)?.approval()
    }

    fn apply(&self, approval: &str) -> anyhow::Result<()> {
        apply(
            &self.data().join("Updates"),
            &self.executable(),
            &self.manifest,
            approval,
        )
    }
}

impl Drop for UpdateFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(windows)]
fn sample_executable(payload: u8) -> Vec<u8> {
    let mut bytes = vec![0_u8; 96];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&64_u32.to_le_bytes());
    bytes[64..68].copy_from_slice(b"PE\0\0");
    bytes[68..70].copy_from_slice(&0x8664_u16.to_le_bytes());
    bytes[84..86].copy_from_slice(&2_u16.to_le_bytes());
    bytes[86..88].copy_from_slice(&2_u16.to_le_bytes());
    bytes[88..90].copy_from_slice(&0x20b_u16.to_le_bytes());
    bytes.push(payload);
    bytes
}

#[cfg(target_os = "linux")]
fn sample_executable(payload: u8) -> Vec<u8> {
    let mut bytes = vec![0_u8; 64];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&3_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&62_u16.to_le_bytes());
    bytes[24..32].copy_from_slice(&64_u64.to_le_bytes());
    bytes.push(payload);
    bytes
}

pub fn signed_replacement_preserves_profile_and_backup_on_retry(
    data_root: &Path,
) -> anyhow::Result<()> {
    let fixture = UpdateFixture::new(data_root)?;
    let profile = fixture.data().join("profile.txt");
    fs::write(&profile, b"profile-state")?;
    let approval = fixture.publish(2, 2)?;

    fixture.apply(&approval)?;
    assert_eq!(fs::read(fixture.executable())?, sample_executable(2));
    assert_eq!(fs::read(&profile)?, b"profile-state");
    fixture.apply(&approval)?;
    let backup = fixture.data().join("Updates").join(PREVIOUS_EXECUTABLE);
    assert_eq!(fs::read(&backup)?, sample_executable(1));

    assert!(fixture.publish(1, 3).is_err());
    assert!(fixture.publish(2, 3).is_err());
    let next_approval = fixture.publish(3, 3)?;
    assert!(fixture.apply(&approval).is_err());
    assert_eq!(fs::read(fixture.executable())?, sample_executable(2));
    fixture.apply(&next_approval)?;
    assert_eq!(fs::read(backup)?, sample_executable(2));
    Ok(())
}

pub fn signatures_and_payload_are_checked_before_replacing_anything(
    data_root: &Path,
) -> anyhow::Result<()> {
    let fixture = UpdateFixture::new(data_root)?;
    let approval = fixture.publish(2, 2)?;
    fs::write(fixture.download.join(EXECUTABLE_NAME), sample_executable(3))?;
    assert!(fixture.apply(&approval).is_err());
    assert!(checked_release(&fixture.data(), &fixture.manifest).is_err());
    assert!(
        !fixture
            .data()
            .join("Updates")
            .join(PREVIOUS_EXECUTABLE)
            .exists()
    );

    let approval = fixture.publish(2, 2)?;
    let mut contents: serde_json::Value = serde_json::from_slice(&fs::read(&fixture.manifest)?)?;
    contents["release"]["sequence"] = 3.into();
    fs::write(&fixture.manifest, serde_json::to_vec(&contents)?)?;
    assert!(fixture.apply(&approval).is_err());

    let other_key = fixture.root.join("other.key");
    create_signing_key(&other_key)?;
    sign_distribution(&fixture.download, 2, &other_key)?;
    assert!(checked_release(&fixture.data(), &fixture.manifest).is_err());
    assert!(pin_publisher(&fixture.data(), &other_key.with_extension("pub")).is_err());
    assert_eq!(fs::read(fixture.executable())?, sample_executable(1));
    Ok(())
}

#[cfg(windows)]
pub fn interrupted_replacement_resumes_when_windows_releases_the_executable(
    data_root: &Path,
) -> anyhow::Result<()> {
    let fixture = UpdateFixture::new(data_root)?;
    let approval = fixture.publish(3, 3)?;
    let held_open = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(fixture.executable())?;
    assert!(fixture.apply(&approval).is_err());
    assert_eq!(fs::read(fixture.executable())?, sample_executable(1));
    assert!(fixture.publish(2, 2).is_err());
    let approval_after_retry = fixture.publish(3, 3)?;
    assert_eq!(approval, approval_after_retry);
    drop(held_open);
    fixture.apply(&approval)?;
    assert_eq!(fs::read(fixture.executable())?, sample_executable(3));
    Ok(())
}

pub fn publisher_cannot_sign_a_non_x64_executable(data_root: &Path) -> anyhow::Result<()> {
    let fixture = UpdateFixture::new(data_root)?;
    let mut executable = sample_executable(2);
    #[cfg(windows)]
    executable[68..70].copy_from_slice(&0x14c_u16.to_le_bytes());
    #[cfg(target_os = "linux")]
    executable[18..20].copy_from_slice(&183_u16.to_le_bytes());
    fs::write(fixture.download.join(EXECUTABLE_NAME), executable)?;
    assert!(sign_distribution(&fixture.download, 2, &fixture.signing_key).is_err());
    assert!(!fixture.manifest.exists());
    Ok(())
}
