use super::*;

/// Explicit, synthetic two-OS check. The host runner passes the disposable
/// ticket to the VM and confirms the comparison out of band. No profile
/// material is copied by the runner. Both processes use the real QUIC path.
pub fn device_handoff_pair(root: &Path, platform: Platform) -> Result<()> {
    ensure!(
        std::env::var("CAMPFIRE_TEST_DEVICE_PAIR").as_deref() == Ok("1"),
        "Explicit fixture only"
    );
    let exchange = root.join("handoff-pair");
    fs::create_dir_all(&exchange)?;
    let source = cfg!(windows);
    let name = if source {
        "windows-host"
    } else {
        "ubuntu-guest"
    };
    let paths = paths(&root.join(campfire_infrastructure::random_id()), name)?;
    #[cfg(windows)]
    {
        for identity in [Identity::Room, Identity::Contacts] {
            PortableIdentityStore
                .load_or_create(&paths.settings, identity)
                .map_err(|error| anyhow::anyhow!("{error}"))?;
        }
        profile_keys::set_enabled(&paths.settings, true)?;
    }
    let device = handoff::device_key(&paths.settings)?.public();
    let mut client = if source {
        start(&paths, &platform)?
    } else {
        start_in_mode(&paths, &platform, EndpointMode::LocalNetwork)?
    };
    let ticket = exchange.join("offer");
    ensure!(
        !exchange.join("compare").exists() && !exchange.join("accept").exists(),
        "Use a clean fixture"
    );
    let mut original = None;
    if source {
        client.open(RoomRequest::Create("Cross-platform room".into()))?;
        let info = opened(&mut client)?;
        ensure!(info.can_manage_shared_pins);
        let id = handoff::account(&paths.settings)?.unwrap();
        original = Some((info.id, id));
        let invitation = offer(&mut client)?;
        fs::write(&ticket, invitation.expose())?;
    } else {
        let invitation = Invitation::from_input(fs::read_to_string(&ticket)?);
        fs::remove_file(&ticket)?;
        for attempt in 0..50 {
            client.request_handoff(Request::Connect(invitation.clone()))?;
            match transfer_event(&mut client, "connect to host")? {
                Event::Failed(Failure::NotReady) if attempt < 49 => {
                    std::thread::sleep(Duration::from_millis(40))
                }
                Event::Compare {
                    transaction,
                    code,
                    role: Role::Receive,
                } => {
                    confirm_pair(&mut client, &exchange, transaction, &code)?;
                    break;
                }
                Event::Failed(error) => bail!("Link: {error:?}"),
                _ => bail!("Missing receiver comparison"),
            }
        }
    }
    if let Some((id, owner)) = original {
        let (transaction, code) = compare(&mut client, Role::Send)?;
        fs::remove_file(&ticket)?;
        confirm_pair(&mut client, &exchange, transaction, &code)?;
        drop(client);
        ensure!(handoff::is_away(&paths.settings)?);
        fs::write(exchange.join("identity"), format!("{id}\n{owner}"))?;
    } else {
        drop(client);
        let mut moved = start(&paths, &platform)?;
        let room = opened(&mut moved)?;
        ensure!(
            room.can_manage_shared_pins && room.title == "Cross-platform room",
            "Wrong room or lost owner rights"
        );
        let account = handoff::account(&paths.settings)?.unwrap();
        let profile = profile_settings::load(&paths.settings)?.value;
        ensure!(
            profile.name == "windows-host" && profile.input_device == "ubuntu-guest-microphone"
        );
        ensure!(handoff::device_key(&paths.settings)?.public() == device);
        fs::write(exchange.join("identity"), format!("{}\n{account}", room.id))?;
    }
    Ok(())
}

fn confirm_pair(client: &mut Client, exchange: &Path, transaction: u64, code: &str) -> Result<()> {
    fs::write(exchange.join("compare"), code)?;
    wait("comparison on the other computer", || {
        Ok(
            (fs::read_to_string(exchange.join("accept")).ok().as_deref() == Some(code))
                .then_some(()),
        )
    })?;
    client.request_handoff(Request::Confirm {
        transaction,
        allow_microphone: false,
    })?;
    restart(client)
}
