//! The commands and skills of the folder a composer writes in.

use super::*;
use crate::composer::{Selection, ShownFolder, folder_read_at};

pub(super) const REFRESH: &str = "server.refreshProviders";
const ACCOUNT: &str = "devReplay";

/// The account and the folder that were asked for, as the server answers.
pub(super) fn answer(config: &Value, asked: &Value) -> Value {
    let mut accounts = config["providers"].as_array().unwrap().iter();
    let account = accounts.find(|account| account["instanceId"] == asked["instanceId"]);
    let mut account = account.unwrap().clone();
    account["workspaceSnapshots"] = json!([{
        "cwd": asked["cwd"], "checkedAt": "2026-12-25T10:00:00.000Z", "slashCommands": [],
        "skills": [{ "name": "tidy", "path": "/tidy/SKILL.md", "enabled": true }],
    }]);
    json!({ "providers": [account] })
}

#[test]
fn a_folder_is_asked_for_once_and_again_when_the_server_found_others() {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    until("the connection", || {
        let server = client.server(&server_key());
        phase(&client) == Some(Phase::Connected) && server.is_some_and(|one| one.config.is_some())
    });
    let selection = Selection {
        instance: ACCOUNT.to_owned(),
        ..Selection::default()
    };
    let config = || {
        client
            .server(&server_key())
            .unwrap()
            .config
            .clone()
            .unwrap()
    };
    let knows = |folder: &str| folder_read_at(&config(), &selection, folder).is_some();
    let show = |composer: &mut ShownFolder, folder: &str| {
        let server = client.server(&server_key()).unwrap();
        composer.show(&client, &server, Some(&selection), Some(folder));
    };
    let asked = || {
        let requests = fake.requests().into_iter();
        requests.filter(|(tag, _)| tag == REFRESH).count()
    };

    let mut composer = ShownFolder::default();
    show(&mut composer, "/harbor");
    until("the folder", || knows("/harbor"));
    // It hears something else, another one opens there, and one in another folder.
    show(&mut composer, "/harbor");
    show(&mut ShownFolder::default(), "/harbor");
    show(&mut ShownFolder::default(), "/lighthouse");
    until("the other folder", || knows("/lighthouse"));
    assert_eq!(asked(), 2);

    // The server sends accounts without their folders.
    let mut accounts = fake.config["providers"].clone();
    for account in accounts.as_array_mut().unwrap() {
        account["workspaceRescannedAt"] = json!("2026-12-25T10:01:00.000Z");
    }
    let payload = json!({ "providers": accounts });
    let news = json!({ "version": 1, "type": "providerStatuses", "payload": payload });
    fake.push.send(Push::Config(news)).unwrap();
    until("the news", || {
        let config = config();
        let mut accounts = config.providers.iter();
        accounts.any(|account| account.workspace_rescanned_at.is_some())
    });
    assert!(knows("/harbor") && knows("/lighthouse"));
    show(&mut composer, "/harbor");
    until("another question", || asked() == 3);
}
