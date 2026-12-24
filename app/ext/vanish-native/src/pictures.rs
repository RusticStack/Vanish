//! The pictures projects bring along, such as a favicon. A server is asked for one when something
//! shows the project, and its address is kept until it no longer loads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::SystemTime;

use vanish_client::ServerKey;
use vanish_client::contracts::AssetResource;

use crate::live;

/// How the address of a project without a picture ends.
const MISSING: &str = "/project-favicon-missing";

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
    Asked,
    Address {
        url: Option<String>,
        until: SystemTime,
    },
}

/// What is known of the pictures of one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picture {
    pub url: Option<String>,
    /// Nobody asked the servers yet.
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
                None => {
                    return Picture {
                        url: None,
                        open: true,
                    };
                }
                Some(Known::Asked) => break,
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

/// Asks for what `known` leaves open. A server that does not answer is asked again by the next
/// call.
pub async fn look_for(places: Vec<Place>) {
    for place in places {
        let without = KNOWN.with_borrow(|known| {
            let place = known.get(&place)?;
            Some(matches!(place, Known::Address { url: None, .. }))
        });
        match without {
            Some(true) => continue,
            Some(false) => return,
            None => {}
        }
        KNOWN.with_borrow_mut(|known| known.insert(place.clone(), Known::Asked));
        let answer = ask(&place).await;
        let found = matches!(&answer, Some(Known::Address { url: Some(_), .. }));
        KNOWN.with_borrow_mut(|known| match answer {
            Some(answer) => known.insert(place, answer),
            None => known.remove(&place),
        });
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
}
