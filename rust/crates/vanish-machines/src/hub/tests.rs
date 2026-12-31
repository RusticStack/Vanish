#![allow(clippy::unwrap_used)]

use super::*;
use crate::{ServerBinaries, SshOptions};

fn build(file: PathBuf) -> Rc<Hub> {
    let options = Options {
        ssh: SshOptions {
            program: file.with_extension("no-ssh"),
            ..SshOptions::default()
        },
        binaries: ServerBinaries {
            version: "0.1.0".to_owned(),
            linux_x64: None,
            linux_arm64: None,
        },
        file,
        askpass: None,
        home: None,
        tailscale: None,
        wsl: false,
        on_change: Box::new(|| {}),
    };
    Rc::new(Hub::new(options, Latest::default(), mpsc::channel(1).0).unwrap())
}

fn remote(id: &str) -> SavedMachine {
    let target = SshTarget::parse(id, "ada", "").unwrap();
    SavedMachine::new(id.to_owned(), Kind::Ssh { target, port: None })
}

#[tokio::test]
async fn a_discovered_computer_keeps_the_first_identity_until_explicitly_forgotten() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("machines.json");
    let hub = build(file.clone());
    let discovered = |id: &str| Environment {
        label: "Desk".into(),
        environment_id: Some(id.into()),
        server_version: None,
    };
    hub.with(|s| {
        s.seen.push(Seen {
            id: "original".into(),
            peer: Peer {
                name: "desk.example".into(),
                label: "Desk".into(),
                address: "100.64.0.2".into(),
                os: "linux".into(),
                online: true,
            },
            environment: Some(discovered("A")),
        })
    });
    set_enabled(hub.clone(), "original".into(), true)
        .await
        .unwrap();
    hub.with(|s| s.seen[0].environment = Some(discovered("B")));
    change(hub.clone(), "original".into(), |machine| {
        machine.weight = 30
    })
    .await
    .unwrap();
    assert_eq!(
        build(file.clone())
            .find("original")
            .unwrap()
            .environment_id
            .as_deref(),
        Some("A")
    );
    remove(hub.clone(), "original".into(), false).await.unwrap();
    let fresh = &hub.snapshot().machines[1];
    assert_ne!(fresh.id, "original");
    assert!(!fresh.enabled);
    set_enabled(hub, fresh.id.clone(), true).await.unwrap();
    assert_eq!(
        build(file)
            .find(&fresh.id)
            .unwrap()
            .environment_id
            .as_deref(),
        Some("B")
    );
}

#[tokio::test]
async fn choosing_a_discovered_name_after_removal_does_not_reuse_the_old_key() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("machines.json");
    let hub = build(file.clone());
    hub.with(|s| {
        s.distributions.push(Distribution {
            id: "wsl-old".into(),
            name: "Linux".into(),
        })
    });
    change(hub.clone(), "wsl-old".into(), |machine| {
        machine.environment_id = Some("old".into());
        machine.pinned = true;
    })
    .await
    .unwrap();
    assert_eq!(hub.snapshot().machines.len(), 2);
    remove(hub.clone(), "wsl-old".into(), false).await.unwrap();
    let fresh = &hub.snapshot().machines[1];
    assert_ne!(fresh.id, "wsl-old");
    assert!(!fresh.pinned && !fresh.enabled && fresh.environment_id.is_none());
    change(hub.clone(), fresh.id.clone(), |machine| {
        machine.label = "WSL".into()
    })
    .await
    .unwrap();
    assert_eq!(hub.snapshot().machines.len(), 2);
    assert_eq!(build(file).snapshot().machines[1].id, fresh.id);
}

#[tokio::test]
async fn delayed_port_hints_cannot_revive_a_disabled_or_removed_computer() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("machines.json");
            let hub = build(file.clone());
            hub.with(|s| s.saved.machines.extend([remote("one"), remote("two")]));
            hub.save().await.unwrap();
            let gate = hub.writer.lock().await;
            remember_port(&hub, "one", 4100);
            remember_port(&hub, "two", 4200);
            // All of the choices reach the same busy writer. An old enable returning from
            // the disk must not reopen an obsolete tunnel.
            let (enable, pin, off, forget, ()) = tokio::join!(
                biased;
                set_enabled(hub.clone(), "one".into(), true),
                change(hub.clone(), "one".into(), |machine| machine.pinned = true),
                set_enabled(hub.clone(), "one".into(), false),
                remove(hub.clone(), "two".into(), false),
                async {
                    assert!(hub.port_waiting.get());
                    assert!(saved::read(&file).unwrap().machines[1].enabled);
                    assert!(!hub.find("one").unwrap().enabled);
                    assert!(hub.find("two").is_err());
                    drop(gate);
                }
            );
            enable.unwrap();
            pin.unwrap();
            off.unwrap();
            forget.unwrap();
            assert!(hub.state.borrow().links.is_empty());
            assert!(!hub.port_waiting.get());
            remember_port(&hub, "two", 4300);
            remember_port(&hub, "one", 4400);
            let restarted = build(file);
            let one = restarted.find("one").unwrap();
            assert!(one.pinned && !one.enabled);
            assert_eq!(one.kind.target().unwrap().1, Some(4100));
            assert!(restarted.find("two").is_err());
            assert_eq!(restarted.state.borrow().saved, hub.state.borrow().saved);
        })
        .await;
}

#[tokio::test]
async fn confirmation_survives_renaming_and_cannot_replace_or_recreate_a_saved_server() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("machines.json");
    let hub = build(file.clone());
    hub.with(|s| s.saved.machines.push(remote("one")));
    remember_environment(hub.clone(), "one".into(), "first".into())
        .await
        .unwrap();
    change(hub.clone(), "one".into(), |m| m.label = "My PC".into())
        .await
        .unwrap();
    remember_environment(hub.clone(), "one".into(), "other".into())
        .await
        .unwrap();
    let restarted = build(file.clone());
    let row = restarted.find("one").unwrap();
    assert_eq!(row.label, "My PC");
    assert_eq!(row.environment_id.as_deref(), Some("first"));
    remove(restarted.clone(), "one".into(), false)
        .await
        .unwrap();
    remember_environment(restarted, "one".into(), "first".into())
        .await
        .unwrap();
    assert!(build(file).find("one").is_err());
}
