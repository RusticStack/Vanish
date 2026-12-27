//! A GitHub with invented releases of Vanish, for a server started with `VANISH_FAKE_RELEASES`.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

pub enum Answer {
    Bytes(Vec<u8>),
    /// So many bytes less than it says.
    CutOff(Vec<u8>, usize),
    To(String),
    Status(u16),
}

#[derive(Default)]
struct Told {
    answers: HashMap<String, Answer>,
    asked: Vec<String>,
}

pub struct Releases {
    pub origin: String,
    told: Arc<Mutex<Told>>,
}

impl Releases {
    pub fn new() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let told = Arc::<Mutex<Told>>::default();
        let known = Arc::clone(&told);
        // Ends with the test.
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let known = Arc::clone(&known);
                std::thread::spawn(move || answer(stream, &known));
            }
        });
        Self { origin, told }
    }

    /// The value of `VANISH_FAKE_RELEASES`.
    pub fn address(&self) -> String {
        format!("{}/releases/", self.origin)
    }

    pub fn put(&self, path: &str, answer: Answer) {
        let mut told = self.told.lock().unwrap();
        told.answers.insert(path.to_owned(), answer);
    }

    /// A file of the newest release, which has this tag. As GitHub does, it sends whoever asks from
    /// one address to the next.
    pub fn publish(&self, tag: &str, name: &str, answer: Answer) {
        let of_tag = format!("/releases/download/{tag}/{name}");
        self.put(
            &format!("/releases/latest/download/{name}"),
            Answer::To(format!("{}{of_tag}", self.origin)),
        );
        self.put(&of_tag, Answer::To(format!("/files/{name}")));
        self.put(&format!("/files/{name}"), answer);
    }

    /// The heads of all requests until now.
    pub fn asked(&self) -> Vec<String> {
        self.told.lock().unwrap().asked.clone()
    }
}

fn answer(mut stream: TcpStream, told: &Mutex<Told>) {
    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
    let head: Vec<String> = lines
        .by_ref()
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .collect();
    let path = head[0].split(' ').nth(1).unwrap().to_owned();
    let from = head.iter().find_map(|line| {
        let range = line.to_lowercase();
        let from = range.strip_prefix("range: bytes=")?.strip_suffix('-')?;
        from.parse::<usize>().ok()
    });
    let mut told = told.lock().unwrap();
    told.asked.push(head.join("\n"));
    let (status, headers, body) = match told.answers.get(&path) {
        Some(Answer::Bytes(bytes)) => part(bytes, from, 0),
        Some(Answer::CutOff(bytes, missing)) => part(bytes, from, *missing),
        Some(Answer::To(address)) => (
            302,
            format!("Location: {address}\r\nContent-Length: 0\r\n"),
            &[][..],
        ),
        Some(Answer::Status(status)) => (*status, "Content-Length: 0\r\n".to_owned(), &[][..]),
        None => (404, "Content-Length: 0\r\n".to_owned(), &[][..]),
    };
    let head = format!("HTTP/1.1 {status} Fake\r\n{headers}Connection: close\r\n\r\n");
    // Refused when Vanish has gone away.
    let _ = stream.write_all(&[head.as_bytes(), body].concat());
}

fn part(bytes: &[u8], from: Option<usize>, missing: usize) -> (u16, String, &[u8]) {
    let rest = bytes.get(from.unwrap_or_default()..).unwrap_or_default();
    let length = format!("Content-Length: {}\r\n", rest.len() + missing);
    (if from.is_some() { 206 } else { 200 }, length, rest)
}
