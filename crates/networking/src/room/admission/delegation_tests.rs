use super::*;
fn fixture() -> (PathBuf, SecretKey, SecretKey, Invite) {
    let directory = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("delegated-permit-{}", random_id()));
    std::fs::create_dir_all(&directory).unwrap();
    let creator = SecretKey::generate();
    let organizer = SecretKey::generate();
    let invite = Invite::create(creator.public().into(), "x".repeat(43), &creator).unwrap();
    (directory, creator, organizer, invite)
}

pub(crate) fn delegated_permit_binds_issuer_certificate_target_and_expiry_while_legacy_permits_still_work()
 {
    let (directory, creator, organizer, invite) = fixture();
    let policy = super::super::delegations::Delegations::load(&directory, &invite).unwrap();
    let certificate = policy
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let member = SecretKey::generate().public();
    let permit = Permit::issue_delegated(&invite, &organizer, member, certificate.clone()).unwrap();
    permit.verify(&invite, member).unwrap();
    assert_eq!(permit.delegated_by(), Some(organizer.public()));
    assert!(permit.expires <= certificate.expires_at);
    assert!(
        permit
            .verify(&invite, SecretKey::generate().public())
            .is_err()
    );
    assert!(
        Permit::issue_delegated(&invite, &SecretKey::generate(), member, certificate.clone())
            .is_err()
    );
    assert!(
        Permit::issue(&invite, &organizer, member)
            .verify(&invite, member)
            .is_err()
    );
    let legacy = Permit::issue(&invite, &creator, member);
    legacy.verify(&invite, member).unwrap();
    assert!(legacy.delegated_by().is_none());
    assert!(
        serde_json::to_value(legacy)
            .unwrap()
            .get("delegation")
            .is_none()
    );
    let mut extended = permit.clone();
    extended.expires = certificate.expires_at + 1;
    extended.signature =
        URL_SAFE_NO_PAD.encode(organizer.sign(&extended.signed_bytes()).to_bytes());
    assert!(extended.verify(&invite, member).is_err());
    let mut changed = permit;
    changed.delegation.as_mut().unwrap().permission_epoch += 1;
    assert!(changed.verify(&invite, member).is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) fn revoking_an_organizer_invalidates_delegated_permits_without_marking_the_guest_revoked()
 {
    let (directory, creator, organizer, invite) = fixture();
    let verifier = Admission::load(&directory, invite.clone(), SecretKey::generate()).unwrap();
    let certificate = verifier
        .delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let member = SecretKey::generate().public();
    let permit = Permit::issue_delegated(&invite, &organizer, member, certificate).unwrap();
    verifier.verify_permit(&permit, member).unwrap();
    verifier
        .delegations
        .set(&creator, organizer.public(), "Organizer", false)
        .unwrap();
    assert!(verifier.verify_permit(&permit, member).is_err());
    assert!(!verifier.access.is_revoked(member));
    verifier
        .delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    assert!(verifier.verify_permit(&permit, member).is_err());
    let certificate = verifier.delegations.active(organizer.public()).unwrap();
    let current = Permit::issue_delegated(&invite, &organizer, member, certificate).unwrap();
    verifier.verify_permit(&current, member).unwrap();
    verifier
        .access
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let error = verifier.verify_permit(&current, member).unwrap_err();
    assert_eq!(
        error.downcast_ref(),
        Some(&AdmissionFailure::AuthorityRevoked)
    );
    assert!(!verifier.access.is_revoked(member));
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) async fn revocation_during_pending_approval_cannot_persist_or_issue_a_new_guest_permit()
{
    use std::sync::Arc;
    let (directory, creator, organizer, invite) = fixture();
    let policy = super::super::delegations::Delegations::load(&directory, &invite).unwrap();
    policy
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let admission = Arc::new(Admission::load(&directory, invite.clone(), organizer).unwrap());
    assert!(admission.can_approve());
    let guest = Member {
        structured_calls: true,
        name: "Guest".into(),
        address: SecretKey::generate().public().into(),
        presence: super::super::Presence::default(),
        contact: None,
    };
    let (internal, mut incoming) = mpsc::channel(8);
    let worker_admission = admission.clone();
    let attempt = tokio::spawn(async move {
        worker_admission
            .authorize(&guest, None, &invite, &internal)
            .await
    });
    let Some(InternalRoomEvent::AdmissionRequested { decision, .. }) = incoming.recv().await else {
        panic!("No approval requested")
    };
    admission
        .delegations
        .set(&creator, admission.identity.public(), "Organizer", false)
        .unwrap();
    decision.send(true).unwrap();
    assert!(attempt.await.unwrap().is_err());
    assert!(!admission.can_approve());
    assert!(
        !directory
            .join("RoomAdmission")
            .join(format!("{}.approved.json", admission.invite.room_id()))
            .exists()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) fn removing_admission_power_keeps_the_organizer_membership_lease_but_access_revocation_does_not()
 {
    let (directory, creator, organizer, invite) = fixture();
    let verifier = Admission::load(&directory, invite.clone(), SecretKey::generate()).unwrap();
    let certificate = verifier
        .delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let own = Permit::issue_delegated(&invite, &organizer, organizer.public(), certificate.clone())
        .unwrap();
    let guest = SecretKey::generate().public();
    let child = Permit::issue_delegated(&invite, &organizer, guest, certificate).unwrap();
    verifier
        .delegations
        .set(&creator, organizer.public(), "Organizer", false)
        .unwrap();
    verifier.verify_permit(&own, organizer.public()).unwrap();
    verifier
        .ensure_active_authority(&own, organizer.public())
        .unwrap();
    assert!(verifier.verify_permit(&child, guest).is_err());
    assert!(verifier.ensure_active_authority(&child, guest).is_err());
    verifier
        .access
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    assert!(verifier.verify_permit(&own, organizer.public()).is_err());
    assert!(
        verifier
            .ensure_active_authority(&own, organizer.public())
            .is_err()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) fn private_calls_cannot_delegate_admission_or_use_a_public_room_delegated_permit() {
    let (directory, creator, organizer, public) = fixture();
    let private = Invite::create_private_call(
        creator.public().into(),
        "y".repeat(43),
        &creator,
        BTreeSet::from([organizer.public()]),
    )
    .unwrap();
    let policy = super::super::delegations::Delegations::load(&directory, &private).unwrap();
    assert!(
        policy
            .set(&creator, organizer.public(), "Organizer", true)
            .is_err()
    );
    assert!(policy.all().is_empty());
    let public_policy = super::super::delegations::Delegations::load(&directory, &public).unwrap();
    let certificate = public_policy
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let member = SecretKey::generate().public();
    let permit = Permit::issue_delegated(&public, &organizer, member, certificate).unwrap();
    assert!(permit.verify(&private, member).is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) async fn accepting_a_valid_delegated_permit_does_not_reissue_or_launder_its_authority() {
    let (directory, creator, organizer, invite) = fixture();
    let second = SecretKey::generate();
    let verifier = Admission::load(&directory, invite.clone(), second.clone()).unwrap();
    verifier
        .delegations
        .set(&creator, organizer.public(), "First organizer", true)
        .unwrap();
    verifier
        .delegations
        .set(&creator, second.public(), "Second organizer", true)
        .unwrap();
    let certificate = verifier.delegations.active(organizer.public()).unwrap();
    let key = SecretKey::generate().public();
    let permit = Permit::issue_delegated(&invite, &organizer, key, certificate).unwrap();
    let member = Member {
        structured_calls: true,
        name: "Previously admitted".into(),
        address: key.into(),
        presence: super::super::Presence::default(),
        contact: None,
    };
    let (internal, mut incoming) = mpsc::channel(8);
    assert!(
        verifier
            .authorize(&member, Some(&permit), &invite, &internal)
            .await
            .unwrap()
            .is_none()
    );
    assert!(incoming.try_recv().is_err());
    assert!(!verifier.has_approved(&key));
    verifier
        .delegations
        .set(&creator, organizer.public(), "First organizer", false)
        .unwrap();
    assert!(verifier.verify_permit(&permit, key).is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) async fn organizer_approval_requires_confirmation_after_revocation_regrant_and_restart()
{
    let (directory, creator, organizer, invite) = fixture();
    let admission = Admission::load(&directory, invite.clone(), organizer.clone()).unwrap();
    admission
        .delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let guest = Member {
        structured_calls: true,
        name: "Guest".into(),
        address: SecretKey::generate().public().into(),
        presence: super::super::Presence::default(),
        contact: None,
    };
    let (internal, mut incoming) = mpsc::channel(8);
    let old_permit = {
        let first = admission.authorize(&guest, None, &invite, &internal);
        tokio::pin!(first);
        tokio::select! {
            result = &mut first => panic!("First entry skipped confirmation: {result:?}"),
            event = incoming.recv() => {
                let Some(InternalRoomEvent::AdmissionRequested { decision, .. }) = event else { panic!("Expected approval") };
                decision.send(true).unwrap();
            }
        }
        first.await.unwrap().unwrap()
    };
    admission
        .delegations
        .set(&creator, organizer.public(), "Organizer", false)
        .unwrap();
    admission
        .delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    drop(admission);
    let restarted = Admission::load(&directory, invite.clone(), organizer).unwrap();
    assert!(
        restarted
            .verify_permit(&old_permit, guest.address.id)
            .is_err()
    );
    let (internal, mut incoming) = mpsc::channel(8);
    let returning = restarted.authorize(&guest, Some(&old_permit), &invite, &internal);
    tokio::pin!(returning);
    tokio::select! {
        result = &mut returning => panic!("Revoked approval survived a new epoch and restart: {result:?}"),
        event = incoming.recv() => {
            let Some(InternalRoomEvent::AdmissionRequested { decision, .. }) = event else { panic!("Expected fresh approval") };
            decision.send(true).unwrap();
        }
    }
    let new_permit = returning.await.unwrap().unwrap();
    restarted
        .verify_permit(&new_permit, guest.address.id)
        .unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) async fn renewal_in_the_same_epoch_preserves_saved_approval_after_restart() {
    let (directory, creator, organizer, invite) = fixture();
    let admission = Admission::load(&directory, invite.clone(), organizer.clone()).unwrap();
    admission
        .delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let guest = Member {
        structured_calls: true,
        name: "Guest".into(),
        address: SecretKey::generate().public().into(),
        presence: super::super::Presence::default(),
        contact: None,
    };
    {
        let (internal, mut incoming) = mpsc::channel(8);
        let attempt = admission.authorize(&guest, None, &invite, &internal);
        tokio::pin!(attempt);
        tokio::select! {
            result = &mut attempt => panic!("Expected initial approval: {result:?}"),
            event = incoming.recv() => {
                let Some(InternalRoomEvent::AdmissionRequested { decision, .. }) = event else { panic!("Expected request") };
                decision.send(true).unwrap();
            }
        }
        attempt.await.unwrap().unwrap();
    }
    admission
        .delegations
        .set(&creator, organizer.public(), "Renewed", true)
        .unwrap();
    drop(admission);
    let restarted = Admission::load(&directory, invite.clone(), organizer).unwrap();
    let (internal, mut incoming) = mpsc::channel(8);
    let permit = tokio::time::timeout(
        Duration::from_secs(2),
        restarted.authorize(&guest, None, &invite, &internal),
    )
    .await
    .expect("Renewal must not ask again")
    .unwrap()
    .unwrap();
    restarted.verify_permit(&permit, guest.address.id).unwrap();
    assert!(incoming.try_recv().is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) fn legacy_approvals_belong_only_to_the_creator_and_unknown_formats_fail_closed() {
    let (directory, creator, organizer, invite) = fixture();
    let guest = SecretKey::generate().public();
    let approvals = directory.join("RoomAdmission");
    std::fs::create_dir_all(&approvals).unwrap();
    let saved = approvals.join(format!("{}.approved.json", invite.room_id()));
    let legacy = serde_json::to_vec(&BTreeSet::from([guest])).unwrap();
    std::fs::write(&saved, &legacy).unwrap();
    let root = Admission::load(&directory, invite.clone(), creator.clone()).unwrap();
    assert!(root.has_approved(&guest));
    root.delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let delegated = Admission::load(&directory, invite.clone(), organizer).unwrap();
    assert!(!delegated.has_approved(&guest));
    assert_eq!(std::fs::read(&saved).unwrap(), legacy);
    let newer = br#"{"version":2,"members":{}}"#;
    std::fs::write(&saved, newer).unwrap();
    assert!(Admission::load(&directory, invite, creator).is_err());
    assert_eq!(std::fs::read(&saved).unwrap(), newer);
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) async fn revocation_and_regrant_while_approval_is_pending_requires_a_new_request() {
    let (directory, creator, organizer, invite) = fixture();
    let admission = Admission::load(&directory, invite.clone(), organizer.clone()).unwrap();
    admission
        .delegations
        .set(&creator, organizer.public(), "Organizer", true)
        .unwrap();
    let guest = Member {
        structured_calls: true,
        name: "Guest".into(),
        address: SecretKey::generate().public().into(),
        presence: super::super::Presence::default(),
        contact: None,
    };
    let (internal, mut incoming) = mpsc::channel(8);
    let attempt = admission.authorize(&guest, None, &invite, &internal);
    tokio::pin!(attempt);
    tokio::select! {
        result = &mut attempt => panic!("Expected approval: {result:?}"),
        event = incoming.recv() => {
            let Some(InternalRoomEvent::AdmissionRequested { decision, .. }) = event else { panic!("Expected request") };
            admission.delegations.set(&creator, organizer.public(), "Organizer", false).unwrap();
            admission.delegations.set(&creator, organizer.public(), "Organizer", true).unwrap();
            decision.send(true).unwrap();
        }
    }
    assert!(attempt.await.is_err());
    assert!(!admission.has_approved(&guest.address.id));
    assert!(
        !directory
            .join("RoomAdmission")
            .join(format!("{}.approved.json", invite.room_id()))
            .exists()
    );
    std::fs::remove_dir_all(directory).unwrap();
}

pub(crate) async fn importing_another_organizer_identity_cannot_reuse_local_approvals_from_the_same_epoch()
 {
    let (directory, creator, first, invite) = fixture();
    let second = SecretKey::generate();
    let admission = Admission::load(&directory, invite.clone(), first.clone()).unwrap();
    let first_certificate = admission
        .delegations
        .set(&creator, first.public(), "First", true)
        .unwrap();
    let second_certificate = admission
        .delegations
        .set(&creator, second.public(), "Second", true)
        .unwrap();
    assert_eq!(
        first_certificate.permission_epoch,
        second_certificate.permission_epoch
    );
    let guest = Member {
        structured_calls: true,
        name: "Guest".into(),
        address: SecretKey::generate().public().into(),
        presence: super::super::Presence::default(),
        contact: None,
    };
    {
        let (internal, mut incoming) = mpsc::channel(8);
        let attempt = admission.authorize(&guest, None, &invite, &internal);
        tokio::pin!(attempt);
        tokio::select! {
            result = &mut attempt => panic!("Expected approval: {result:?}"),
            event = incoming.recv() => {
                let Some(InternalRoomEvent::AdmissionRequested { decision, .. }) = event else { panic!("Expected request") };
                decision.send(true).unwrap();
            }
        }
        attempt.await.unwrap().unwrap();
    }
    assert!(admission.has_approved(&guest.address.id));
    drop(admission);
    let restored = Admission::load(&directory, invite, second).unwrap();
    assert!(restored.can_approve());
    assert!(
        !restored.has_approved(&guest.address.id),
        "Approval belongs to a different organizer key"
    );
    std::fs::remove_dir_all(directory).unwrap();
}
