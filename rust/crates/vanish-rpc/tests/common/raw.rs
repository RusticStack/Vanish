//! A WebSocket written independently of the crate's, with no compression, so tests can see and
//! send exact frames.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Text(String),
    Close(Option<u16>),
    Ping,
    Pong,
    /// The stream ended without a close frame.
    End,
}

pub struct Raw<S> {
    io: S,
    /// A client masks what it sends.
    client: bool,
}

async fn head<S: AsyncRead + Unpin>(io: &mut S) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(io.read_u8().await.expect("upgrade head"));
    }
    String::from_utf8(head).expect("ascii head")
}

impl<S: AsyncRead + AsyncWrite + Unpin> Raw<S> {
    /// Upgrades as a client that offers no compression.
    pub async fn client(mut io: S, target: &str) -> Self {
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: test\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        io.write_all(request.as_bytes())
            .await
            .expect("send upgrade");
        assert!(head(&mut io).await.starts_with("HTTP/1.1 101 "));
        Self { io, client: true }
    }

    /// Answers an upgrade request without agreeing to compression. Returns the request line.
    pub async fn server(mut io: S) -> (Self, String) {
        let request = head(&mut io).await;
        let key = request
            .lines()
            .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
            .expect("key");
        let upgrade = vanish_rpc::ws::Upgrade::accept(key, None, vanish_rpc::ws::Compression::Off)
            .expect("upgrade");
        let mut response = "HTTP/1.1 101 Switching Protocols\r\n".to_owned();
        for (name, value) in upgrade.headers {
            response.push_str(&format!("{name}: {value}\r\n"));
        }
        response.push_str("\r\n");
        io.write_all(response.as_bytes())
            .await
            .expect("answer upgrade");
        let line = request.lines().next().expect("request line").to_owned();
        (Self { io, client: false }, line)
    }

    pub async fn send_frame(&mut self, first: u8, payload: &[u8]) {
        let mut frame = vec![first];
        let mask_bit = if self.client { 0x80 } else { 0 };
        match payload.len() {
            len @ 0..126 => frame.push(mask_bit | len as u8),
            len @ 126..65536 => {
                frame.push(mask_bit | 126);
                frame.extend((len as u16).to_be_bytes());
            }
            len => {
                frame.push(mask_bit | 127);
                frame.extend((len as u64).to_be_bytes());
            }
        }
        if self.client {
            let key = [9, 8, 7, 6];
            frame.extend(key);
            frame.extend(payload.iter().zip(key.iter().cycle()).map(|(b, k)| b ^ k));
        } else {
            frame.extend(payload);
        }
        // The peer may already have closed, which the next `recv` shows.
        let _ = self.io.write_all(&frame).await;
    }

    pub async fn send(&mut self, text: &str) {
        self.send_frame(0x81, text.as_bytes()).await;
    }

    pub async fn close(&mut self, code: u16) {
        self.send_frame(0x88, &code.to_be_bytes()).await;
    }

    /// The next frame. Not cancel safe, unlike a timeout that expires before a frame starts.
    pub async fn recv(&mut self) -> Frame {
        let Ok(first) = self.io.read_u8().await else {
            return Frame::End;
        };
        let second = self.io.read_u8().await.expect("length");
        assert_eq!(second & 0x80 != 0, !self.client, "masking");
        let len = match second & 0x7F {
            126 => usize::from(self.io.read_u16().await.expect("length")),
            127 => self.io.read_u64().await.expect("length") as usize,
            len => usize::from(len),
        };
        let mut key = [0; 4];
        if !self.client {
            self.io.read_exact(&mut key).await.expect("mask");
        }
        let mut payload = vec![0; len];
        self.io.read_exact(&mut payload).await.expect("payload");
        for (byte, key) in payload.iter_mut().zip(key.iter().cycle()) {
            *byte ^= key;
        }
        assert_eq!(first & 0x70, 0, "no extension was agreed");
        match first & 0x0F {
            0x1 => Frame::Text(String::from_utf8(payload).expect("utf-8")),
            0x8 => Frame::Close(
                payload
                    .first_chunk::<2>()
                    .map(|code| u16::from_be_bytes(*code)),
            ),
            0x9 => Frame::Ping,
            0xA => Frame::Pong,
            other => panic!("unexpected opcode {other}"),
        }
    }

    pub async fn text(&mut self) -> String {
        match self.recv().await {
            Frame::Text(text) => text,
            other => panic!("expected text, got {other:?}"),
        }
    }
}
