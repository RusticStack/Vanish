//! The screen of an Android device, followed over a WebSocket of its own.

use tokio::io::AsyncWriteExt;

use super::preview::{ToViewer, acks, count, jpeg, push, said, tell};
use super::*;
use crate::CommandError;
use crate::device::wire::{Button, FromServer, FromViewer};
use crate::device::{DeviceScreen, Fingers, ScreenLink, scroll};
use crate::preview::{Point, Shown};

pub(super) const PATH: &str = "/api/device-stream/ws?";

/// Of one device there is a picture, the other one is off.
pub(super) async fn serve_still(mut stream: TcpStream, head: &str) {
    let (status, body) = if head.starts_with("GET /api/device-stream/screenshot?deviceId=Pixel+9 ")
    {
        ("200 OK", "png")
    } else {
        ("409 Conflict", r#"{"message":"Tablet is off."}"#)
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(answer.as_bytes()).await.unwrap();
}

fn connected() -> (Arc<Fake>, Host, Client, DeviceScreen) {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    let screen = client.device_screen(server_key(), "Pixel 9".to_owned());
    (fake, host, client, screen)
}

fn was_told(fake: &Fake, kind: &str) -> bool {
    let requests = fake.requests();
    requests.iter().any(|(_, message)| message["type"] == kind)
}

#[test]
fn a_shown_screen_draws_and_takes_input_once_it_is_seen() {
    let (fake, _host, client, screen) = connected();
    screen.show(|| {});
    settle();
    assert_eq!(count(&fake, "open"), 0, "its size is not known yet");
    screen.resize((270.0, 600.0), 2.0);
    until("the viewer", || count(&fake, "open") == 1);
    let open = fake.requests().into_iter().find(|(what, _)| what == "open");
    assert_eq!(
        open.unwrap().1,
        "/api/device-stream/ws?deviceId=Pixel+9&width=540&height=1200&paused=false"
    );
    until("the link", || screen.take().link == ScreenLink::Live);
    let home = || FromViewer::Button {
        button: Button::Home,
    };
    assert!(!screen.send(home()), "nobody presses what they do not see");
    until("the news that it takes long", || screen.take().late);

    push(&fake, ToViewer::Picture(jpeg(54, 120, [30, 30, 200])));
    until("the picture", || screen.picture().is_some());
    until("its acknowledgement", || acks(&fake) == 1);
    assert!(!screen.take().late);

    let shown = Shown {
        view: (270.0, 600.0),
        page: (54.0, 120.0),
    };
    let at = |x: f64, y: f64| Point { x, y };
    let mut fingers = Fingers::default();
    assert!(screen.send(home()));
    assert!(screen.send(fingers.down(&shown, at(135.0, 300.0), 0).unwrap()));
    for y in 301..340 {
        screen.send(fingers.moved(&shown, at(135.0, y.into()), 0).unwrap());
    }
    assert!(screen.send(fingers.up(&shown, at(135.0, 360.0), 0).unwrap()));
    screen.send(scroll(&shown, at(135.0, 300.0), at(0.0, 2.0)).unwrap());
    until("the wheel", || was_told(&fake, "scroll"));
    let said = said(&fake);
    assert_eq!(said[0], json!({ "type": "button", "button": "home" }));
    assert_eq!(
        said[1],
        json!({ "type": "touch", "phase": "down", "x": 0.5, "y": 0.5, "finger": 0 })
    );
    assert!(said.len() < 30, "moves go out together: {said:?}");
    assert_eq!(said[said.len() - 2]["phase"], "up");

    client.set_mode(Mode::Minimized);
    until("the pause", || was_told(&fake, "pause"));
    client.set_mode(Mode::Foreground);
    until("the pictures' return", || was_told(&fake, "resume"));
    screen.resize((265.0, 590.0), 2.0);
    screen.resize((540.0, 1200.0), 2.0);
    until("the larger size", || was_told(&fake, "size"));
    screen.hide();
    until("the end of the connection", || count(&fake, "left") == 1);
    assert!(screen.picture().is_some(), "the last picture stays");
}

#[test]
fn a_screen_says_why_it_shows_nothing_and_comes_back() {
    let (fake, _host, client, screen) = connected();
    screen.show(|| {});
    screen.resize((270.0, 600.0), 1.0);
    until("the viewer", || count(&fake, "open") == 1);
    tell(
        &fake,
        &FromServer::Waiting {
            message: "The phone is locked out.".to_owned(),
        },
    );
    until("the reason", || screen.take().waiting.is_some());
    push(&fake, ToViewer::Picture(jpeg(54, 120, [30, 30, 200])));
    until("the picture", || screen.take().waiting.is_none());

    push(&fake, ToViewer::Close(1012, ""));
    until("the next connection", || count(&fake, "open") == 2);
    until("the link", || screen.take().link == ScreenLink::Live);
    push(&fake, ToViewer::Close(4500, "Pixel 9 is off."));
    until("the end", || {
        screen.take().link == ScreenLink::Unavailable("Pixel 9 is off.".to_owned())
    });
    settle();
    assert_eq!(count(&fake, "open"), 2);
    screen.show(|| {});
    until("another try", || count(&fake, "open") == 3);
    push(&fake, ToViewer::Close(4404, "The device is gone."));
    until("the end for good", || {
        screen.take().link == ScreenLink::Gone("The device is gone.".to_owned())
    });

    until("the connection", || {
        phase(&client) == Some(Phase::Connected)
    });
    let still = |device: &str| client.device_screenshot(server_key(), device).wait();
    assert_eq!(still("Pixel 9").unwrap(), "png");
    let Err(CommandError::Refused { message, .. }) = still("Tablet") else {
        panic!("it is off");
    };
    assert_eq!(message, "Tablet is off.");
}
