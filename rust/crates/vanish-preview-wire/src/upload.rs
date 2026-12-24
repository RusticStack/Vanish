//! Files for a page's file chooser, as the body of one request: for each file its name and its
//! size, a line each, then its bytes. A body without a file cancels the chooser.

/// A name longer than this is no file name of any system.
const MAX_HEAD: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the files are not as they were announced")
    }
}

impl std::error::Error for Malformed {}

/// What stands before the bytes of a file.
#[must_use]
pub fn head(name: &str, size: u64) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("{name}\n{size}\n")
}

#[derive(Debug, PartialEq, Eq)]
pub enum Part<'a> {
    /// A file begins.
    File { name: String, size: u64 },
    /// More of the file that began last.
    Bytes(&'a [u8]),
}

/// Takes the body apart as it arrives, in pieces of any length.
#[derive(Debug, Default)]
pub struct Reader {
    head: Vec<u8>,
    /// Bytes of the file that are still to come.
    left: u64,
}

impl Reader {
    /// The next part, taken off the front of `bytes`; none when more must arrive first.
    ///
    /// # Errors
    /// The body is not one of files.
    pub fn next<'a>(&mut self, bytes: &mut &'a [u8]) -> Result<Option<Part<'a>>, Malformed> {
        if self.left > 0 {
            if bytes.is_empty() {
                return Ok(None);
            }
            let most = usize::try_from(self.left).unwrap_or(usize::MAX);
            let (now, later) = bytes.split_at(most.min(bytes.len()));
            *bytes = later;
            self.left -= now.len() as u64;
            return Ok(Some(Part::Bytes(now)));
        }
        while let Some((byte, rest)) = bytes.split_first() {
            *bytes = rest;
            self.head.push(*byte);
            if self.head.len() > MAX_HEAD {
                return Err(Malformed);
            }
            if *byte == b'\n' && self.head.iter().filter(|byte| **byte == b'\n').count() == 2 {
                let head = String::from_utf8(std::mem::take(&mut self.head));
                let head = head.map_err(|_| Malformed)?;
                let mut lines = head.lines();
                let (Some(name), Some(Ok(size))) =
                    (lines.next(), lines.next().map(str::parse::<u64>))
                else {
                    return Err(Malformed);
                };
                self.left = size;
                return Ok(Some(Part::File {
                    name: name.to_owned(),
                    size,
                }));
            }
        }
        Ok(None)
    }

    /// Whether the body may end here.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.left == 0 && self.head.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(body: &[u8], piece: usize) -> Result<Vec<(String, Vec<u8>)>, Malformed> {
        let mut reader = Reader::default();
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for mut bytes in body.chunks(piece) {
            while let Some(part) = reader.next(&mut bytes)? {
                match part {
                    Part::File { name, .. } => files.push((name, Vec::new())),
                    Part::Bytes(more) => files.last_mut().unwrap().1.extend_from_slice(more),
                }
            }
        }
        reader.is_complete().then_some(files).ok_or(Malformed)
    }

    #[test]
    fn files_arrive_in_pieces_of_any_length() {
        let mut body = head("a\nb.txt", 5).into_bytes();
        body.extend_from_slice(b"1\n2\n3");
        body.extend_from_slice(head("empty", 0).as_bytes());
        body.extend_from_slice(head("ü.bin", 2).as_bytes());
        body.extend_from_slice(&[0, 255]);
        for piece in [1, 2, 7, body.len()] {
            let files = read(&body, piece).unwrap();
            assert_eq!(
                files,
                [
                    ("a b.txt".to_owned(), b"1\n2\n3".to_vec()),
                    ("empty".to_owned(), Vec::new()),
                    ("ü.bin".to_owned(), vec![0, 255]),
                ]
            );
        }
        assert_eq!(read(b"", 1), Ok(Vec::new()));
        assert_eq!(read(&body[..body.len() - 1], 4), Err(Malformed));
        assert_eq!(read(b"name\nmany\n", 4), Err(Malformed));
        assert_eq!(read(&[b'x'; 5000], 100), Err(Malformed));
    }
}
