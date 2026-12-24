//! A tab of the server's browser, followed over a WebSocket of its own.

use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;
use tokio::io::AsyncWriteExt;
use vanish_rpc::ws::{Compression, Message, WebSocket};

use super::*;
use crate::preview::wire::{Controller, Found, FromServer, FromViewer};
use crate::preview::{
    BrowserTab, Button, Hand, Link, Modifiers, Point, TabEvent, address, viewport,
};
use crate::{CommandError, FeedEvent, SaveStep};

#[derive(Debug, Clone)]
pub(super) enum ToViewer {
    Text(Value),
    Picture(Vec<u8>),
    Close(u16, &'static str),
}

pub(super) const PATH: &str = "/api/preview-stream/ws?";

pub(super) async fn serve<S>(target: &str, socket: WebSocket<S>, fake: &Fake)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let note = |what: &str, message: Value| {
        fake.requests
            .lock()
            .unwrap()
            .push((what.to_owned(), message));
    };
    let mut pushes = fake.push.subscribe();
    let (mut reader, mut writer) = socket.split();
    note("open", target.into());
    loop {
        tokio::select! {
            message = reader.next() => match message {
                Ok(Message::Text(text)) => note("viewer", serde_json::from_str(&text).unwrap()),
                Ok(_) => {}
                Err(_) => return note("left", Value::Null),
            },
            push = pushes.recv() => {
                let Ok(Push::Viewer(push)) = push else {
                    continue;
                };
                match push {
                    ToViewer::Text(value) => {
                        writer.push_text(&value.to_string(), Compression::Off).unwrap();
                    }
                    ToViewer::Picture(jpeg) => writer.push_binary(&jpeg).unwrap(),
                    ToViewer::Close(code, reason) => {
                        writer.push_close_reason(code, reason).unwrap();
                        writer.flush().await.unwrap();
                        return;
                    }
                }
                writer.flush().await.unwrap();
            }
        }
    }
}

/// Files, both ways. The files of an upload come back as the reason they are refused for.
pub(super) async fn serve_files(mut stream: TcpStream, head: &str) {
    use tokio::io::AsyncReadExt;
    let length: usize = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    let (status, answer) = if head.starts_with("GET ") {
        ("200 OK", b"downloaded".to_vec())
    } else if body.is_empty() {
        ("200 OK", Vec::new())
    } else {
        ("409 Conflict", body)
    };
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\n\r\n",
        answer.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(&answer).await.unwrap();
}

pub(super) fn jpeg(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let pixels = color.repeat((width * height) as usize);
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 90)
        .encode(&pixels, width, height, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

pub(super) fn tell(fake: &Fake, message: &impl serde::Serialize) {
    push(fake, ToViewer::Text(serde_json::to_value(message).unwrap()));
}

pub(super) fn push(fake: &Fake, message: ToViewer) {
    fake.push.send(Push::Viewer(message)).unwrap();
}

fn control(fake: &Fake, controller: Controller) {
    tell(
        fake,
        &FromServer::Control {
            can_operate: true,
            controller,
            generation: 1,
            dialog: None,
        },
    );
}

/// What the viewer sent, but for the acknowledgements.
pub(super) fn said(fake: &Fake) -> Vec<Value> {
    let requests = fake.requests();
    let of_viewer = requests.into_iter().filter(|(what, _)| what == "viewer");
    of_viewer
        .map(|(_, message)| message)
        .filter(|message| message["type"] != "ack")
        .collect()
}

pub(super) fn count(fake: &Fake, what: &str) -> usize {
    let requests = fake.requests();
    requests.iter().filter(|(name, _)| name == what).count()
}

pub(super) fn acks(fake: &Fake) -> usize {
    let requests = fake.requests();
    let acks = requests
        .iter()
        .filter(|(_, message)| message["type"] == "ack");
    acks.count()
}

fn connected() -> (Arc<Fake>, Host, Client, BrowserTab) {
    let fake = Arc::new(Fake::small());
    let host = host(&fake);
    let client = Client::start(Options::default()).unwrap();
    client.add_server(target(host.address));
    let tab = client.browser_tab(server_key(), "thread 1".into(), "tab-1".to_owned());
    (fake, host, client, tab)
}

#[test]
fn a_shown_tab_draws_its_page_and_takes_input_only_while_it_has_the_page() {
    let (fake, _host, client, tab) = connected();
    let woken = Arc::new(AtomicUsize::new(0));
    let wakes = woken.clone();
    tab.show(true, move || {
        wakes.fetch_add(1, Ordering::SeqCst);
    });
    settle();
    assert_eq!(count(&fake, "open"), 0, "its size is not known yet");
    tab.resize((640.4, 400.0), 1.5);
    until("the viewer", || count(&fake, "open") == 1);
    let open = fake.requests().into_iter().find(|(what, _)| what == "open");
    assert_eq!(
        open.unwrap().1,
        "/api/preview-stream/ws?threadId=thread%201&tabId=tab-1&maxWidth=961&maxHeight=600\
         &quality=70&interactive=true&paused=false"
    );
    assert!(!tab.send(FromViewer::TakeControl), "not offered yet");

    tell(
        &fake,
        &FromServer::Viewport {
            width: 640,
            height: 400,
        },
    );
    push(&fake, ToViewer::Picture(jpeg(64, 40, [200, 30, 30])));
    until("the picture", || tab.picture().is_some());
    let picture = tab.picture().unwrap();
    assert_eq!((picture.width, picture.height), (64, 40));
    let pixels: &[u8] = (*picture).as_ref();
    assert_eq!(pixels.len(), 64 * 40 * 4);
    for (got, wanted) in pixels[..4].iter().zip([200_u8, 30, 30, 255]) {
        assert!(got.abs_diff(wanted) < 6, "{:?}", &pixels[..4]);
    }
    push(&fake, ToViewer::Picture(Vec::new()));
    until("both acknowledgements", || acks(&fake) == 2);
    assert_eq!(tab.state().page, Some((640, 400)));
    assert!(woken.load(Ordering::SeqCst) > 0);

    // Somebody else has the page.
    control(&fake, Controller::Agent);
    until("the controller", || tab.state().controller.is_some());
    let mut hand = Hand::default();
    let (plain, spot) = (Modifiers::default(), Point { x: 5.0, y: 6.0 });
    assert!(!tab.send(hand.moved(spot, plain)));
    assert!(tab.send(FromViewer::TakeControl));
    until("the wish", || said(&fake).len() == 1);

    control(&fake, Controller::You);
    until("the page's new size", || said(&fake).len() == 2);
    assert_eq!(
        said(&fake)[1],
        json!({ "type": "resize", "width": 640.0, "height": 400.0 })
    );
    fake.take_requests();
    for x in 0..50 {
        let place = Point {
            x: x.into(),
            y: 1.0,
        };
        assert!(tab.send(hand.moved(place, plain)));
    }
    let delta = Point { x: 0.0, y: 10.0 };
    tab.send(Hand::wheel(spot, delta, plain));
    tab.send(Hand::wheel(spot, delta, plain));
    tab.send(hand.down(Button::Left, spot, spot, plain, Instant::now()));
    until("the click", || {
        said(&fake)
            .last()
            .is_some_and(|last| last["action"] == "down")
    });
    let said = said(&fake);
    assert!(said.len() < 20, "moves go out together: {said:?}");
    let wheel: f64 = said.iter().filter_map(|one| one["deltaY"].as_f64()).sum();
    assert!((wheel - 20.0).abs() < 0.01);

    client.set_mode(Mode::Minimized);
    until("the pause", || {
        fake.requests()
            .iter()
            .any(|(_, message)| message["type"] == "pause")
    });
    client.set_mode(Mode::Foreground);
    until("the pictures' return", || {
        fake.requests()
            .iter()
            .any(|(_, message)| message["type"] == "resume")
    });
    tab.hide();
    until("the end of the connection", || count(&fake, "left") == 1);
    assert!(tab.picture().is_some(), "the last picture stays");
}

#[test]
fn a_page_that_was_replaced_comes_back_and_one_that_is_gone_does_not() {
    let (fake, _host, _client, tab) = connected();
    tab.show(true, || {});
    tab.resize((300.0, 200.0), 1.0);
    until("the viewer", || count(&fake, "open") == 1);
    control(&fake, Controller::You);
    tell(
        &fake,
        &FromServer::Popup {
            tab_id: "tab-2".to_owned(),
        },
    );
    tell(&fake, &FromServer::Unknown);
    tell(
        &fake,
        &FromServer::Clipboard {
            text: "copied".to_owned(),
        },
    );
    let mut events = Vec::new();
    until("two events", || {
        events.extend(tab.take());
        events.len() == 2
    });
    assert_eq!(
        events,
        [
            TabEvent::Popup("tab-2".to_owned()),
            TabEvent::Copied("copied".to_owned())
        ]
    );

    let found = |query: &str| {
        let query = query.to_owned();
        FromServer::Found(Found {
            query,
            count: 3,
            at: 1,
            more: false,
        })
    };
    tell(&fake, &found("ab"));
    until("the matches", || {
        tab.state().found.is_some_and(|found| found.count == 3)
    });
    tell(&fake, &found(""));
    until("the end of the search", || tab.state().found.is_none());

    push(&fake, ToViewer::Close(1012, ""));
    until("the next connection", || count(&fake, "open") == 2);
    assert_eq!(tab.state().controller, None);
    push(&fake, ToViewer::Close(4404, ""));
    until("the end", || tab.state().link == Link::Gone);
    settle();
    assert_eq!(count(&fake, "open"), 2);

    // Trying again is showing it again.
    tab.show(true, || {});
    until("another try", || count(&fake, "open") == 3);
    tell(
        &fake,
        &FromServer::Unavailable {
            message: "No browser.".to_owned(),
        },
    );
    push(&fake, ToViewer::Close(4500, ""));
    until("the reason", || {
        tab.state().link == Link::Unavailable("No browser.".to_owned())
    });
}

#[test]
fn files_go_to_the_page_and_come_from_it() {
    let (_fake, _host, client, tab) = connected();
    until("the connection", || {
        phase(&client) == Some(Phase::Connected)
    });
    let folder = tempfile::tempdir().unwrap();
    let to = folder.path().join("saved.txt");
    let mut feed =
        client.save_browser_download(server_key(), tab.thread(), tab.tab(), "d 1", to.clone());
    let mut last = None;
    until("the file", || {
        while let Some(event) = feed.try_next() {
            last = Some(event);
        }
        feed.is_over()
    });
    assert_eq!(last, Some(FeedEvent::Value(SaveStep::Saved)));
    assert_eq!(std::fs::read(&to).unwrap(), b"downloaded");

    let answer = |files| {
        client
            .answer_file_chooser(server_key(), tab.thread(), tab.tab(), "c1", files)
            .wait()
    };
    assert_eq!(answer(Vec::new()), Ok(()));
    let Err(CommandError::Refused { message, .. }) = answer(vec![to]) else {
        panic!("the fake refuses files");
    };
    assert_eq!(message, "saved.txt\n10\ndownloaded");
    assert!(
        answer(vec![folder.path().to_owned()]).is_err(),
        "a folder is no file"
    );
}

#[test]
fn the_shared_rules_are_reachable() {
    assert_eq!(
        address::normalize("localhost:3000").unwrap(),
        "http://localhost:3000/"
    );
    assert_eq!(viewport::PRESETS.len(), 17);
}
