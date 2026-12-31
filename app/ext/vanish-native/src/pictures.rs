//! The pictures projects bring along, such as a favicon. A server is asked for one when something
//! shows the project, and its address is kept until it no longer loads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use tokio::sync::watch;
use vanish_client::ServerKey;
use vanish_client::contracts::AssetResource;

use crate::live;

/// How the address of a project without a picture ends.
const MISSING: &str = "/project-favicon-missing";
/// How long a server that gave no answer is left alone. Every answer has what shows the project
/// look again, so without a pause a server that always fails would be asked without end.
const PAUSE: Duration = Duration::from_secs(60);

/// A checkout that may have a picture.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub server: ServerKey,
    /// The folder of the project.
    pub folder: String,
    /// The picture someone chose, in that folder.
    pub chosen: Option<String>,
}

enum Known {
    Asked(watch::Receiver<()>),
    Address {
        url: Option<String>,
        until: SystemTime,
    },
    /// The server gave no answer.
    Failed {
        until: SystemTime,
    },
}

/// What is known of the pictures of one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picture {
    pub url: Option<String>,
    /// Ask or join a request for this checkout.
    pub open: bool,
}

thread_local! {
    static KNOWN: RefCell<HashMap<Place, Known>> = RefCell::default();
}

/// The picture of a project with these checkouts: that of the first that has one.
pub fn known(places: &[Place]) -> Picture {
    KNOWN.with_borrow(|known| {
        for place in places {
            match known.get(place) {
                Some(Known::Failed { until }) if *until > SystemTime::now() => {}
                None | Some(Known::Failed { .. } | Known::Asked(_)) => {
                    return Picture {
                        url: None,
                        open: true,
                    };
                }
                Some(Known::Address { url: Some(url), .. }) => {
                    return Picture {
                        url: Some(url.clone()),
                        open: false,
                    };
                }
                Some(Known::Address { url: None, .. }) => {}
            }
        }
        Picture::default()
    })
}

/// Asks for what `known` leaves open.
pub async fn look_for(places: impl AsRef<[Place]>) {
    for place in places.as_ref() {
        // A regrouped project can await the same checkout under a new key. Closing the
        // sender also wakes these readers if the first request was cancelled.
        while let Some(mut wait) = KNOWN.with_borrow(|known| match known.get(place) {
            Some(Known::Asked(wait)) if wait.has_changed().is_ok() => Some(wait.clone()),
            _ => None,
        }) {
            let _ = wait.changed().await;
        }
        let without = KNOWN.with_borrow(|known| match known.get(place)? {
            Known::Failed { until } => (*until > SystemTime::now()).then_some(true),
            Known::Address { url, .. } => Some(url.is_none()),
            Known::Asked(_) => None,
        });
        match without {
            Some(true) => continue,
            Some(false) => return,
            None => {}
        }
        let (reading, wait) = watch::channel(());
        KNOWN.with_borrow_mut(|known| known.insert(place.clone(), Known::Asked(wait)));
        let answer = ask(place).await.unwrap_or_else(|| Known::Failed {
            until: SystemTime::now() + PAUSE,
        });
        let found = matches!(&answer, Known::Address { url: Some(_), .. });
        KNOWN.with_borrow_mut(|known| known.insert(place.clone(), answer));
        drop(reading);
        if found {
            return;
        }
    }
}

async fn ask(place: &Place) -> Option<Known> {
    let mut resource = serde_json::json!({ "_tag": "project-favicon", "cwd": place.folder });
    if let Some(chosen) = &place.chosen {
        resource["path"] = chosen.as_str().into();
    }
    let resource: AssetResource = serde_json::from_value(resource).ok()?;
    let address = live::command(|client| client.asset_address(place.server.clone(), resource))
        .await
        .ok()?;
    Some(Known::Address {
        url: (!address.url.ends_with(MISSING)).then_some(address.url),
        until: address.expires_at,
    })
}

/// The picture that showed did not load. One whose address is too old is open again, any other is
/// left out from now on.
pub fn failed(places: &[Place]) {
    KNOWN.with_borrow_mut(|known| {
        let shown = places
            .iter()
            .find(|place| matches!(known.get(place), Some(Known::Address { url: Some(_), .. })));
        let Some(place) = shown else { return };
        if let Some(Known::Address { url, until }) = known.get_mut(place) {
            if *until > SystemTime::now() {
                *url = None;
            } else {
                known.remove(place);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn a_recreated_badge_waits_for_the_same_checkout() {
        let places = [Place {
            server: ServerKey::new("shared"),
            folder: "same folder".into(),
            chosen: None,
        }];
        let (reading, wait) = watch::channel(());
        KNOWN.with_borrow_mut(|known| known.insert(places[0].clone(), Known::Asked(wait)));
        assert!(known(&places).open);
        let join = async {
            look_for(&places).await;
            assert_eq!(known(&places).url.as_deref(), Some("shared picture"));
        };
        let answer = async {
            let picture = Known::Address {
                url: Some("shared picture".into()),
                until: SystemTime::now() + PAUSE,
            };
            KNOWN.with_borrow_mut(|known| known.insert(places[0].clone(), picture));
            drop(reading);
        };
        tokio::join!(biased; join, answer);
    }

    #[test]
    fn the_first_checkout_with_a_picture_gives_it() {
        let place = |folder: &str| Place {
            server: ServerKey::new("local"),
            folder: folder.to_owned(),
            chosen: None,
        };
        let put = |folder: &str, url: Option<&str>, until| {
            let url = url.map(str::to_owned);
            KNOWN.with_borrow_mut(|known| {
                known.insert(place(folder), Known::Address { url, until })
            });
        };
        let places = [place("a"), place("b")];
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        assert!(known(&places).open);
        put("a", None, later);
        assert!(known(&places).open, "the second one was not asked");
        put("b", Some("http://b"), later);
        assert_eq!(known(&places).url.as_deref(), Some("http://b"));

        failed(&places);
        assert_eq!(known(&places), Picture::default(), "it is no picture");
        put("b", Some("http://b"), SystemTime::UNIX_EPOCH);
        failed(&places);
        assert!(known(&places).open, "the address was too old");
    }

    #[test]
    fn a_server_without_an_answer_is_left_alone_for_a_while() {
        let place = Place {
            server: ServerKey::new("silent"),
            folder: "a".to_owned(),
            chosen: None,
        };
        let put = |until| {
            KNOWN.with_borrow_mut(|known| known.insert(place.clone(), Known::Failed { until }))
        };
        put(SystemTime::now() + PAUSE);
        assert_eq!(known(std::slice::from_ref(&place)), Picture::default());
        put(SystemTime::UNIX_EPOCH);
        assert!(known(std::slice::from_ref(&place)).open);
    }
}
