//! The second version of adb's shell: output, errors and the exit code apart, bytes unchanged.
//! Every Android since 7 has it.

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

use super::AdbError;

const STDIN: u8 = 0;
const STDOUT: u8 = 1;
const STDERR: u8 = 2;
const EXIT: u8 = 3;
const LARGEST_PACKET: usize = 1 << 20;

/// A command that runs on a device. It ends when this is dropped.
pub(crate) struct Shell(BufReader<TcpStream>);

pub(crate) enum Packet {
    Out(Vec<u8>),
    Error(Vec<u8>),
    Exit(u8),
}

#[derive(Debug, Default)]
pub(crate) struct Output {
    pub(crate) out: Vec<u8>,
    pub(crate) errors: Vec<u8>,
    pub(crate) code: u8,
}

impl Output {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }

    pub(crate) fn success(self) -> Result<String, AdbError> {
        if self.code == 0 {
            return Ok(self.text());
        }
        let mut output = String::from_utf8_lossy(&self.errors).into_owned();
        output.push_str(&self.text());
        Err(AdbError::Exit {
            code: self.code,
            output,
        })
    }
}

impl Shell {
    pub(super) fn new(stream: TcpStream) -> Self {
        Self(BufReader::with_capacity(32 << 10, stream))
    }

    /// The next piece of output, or nothing when the device closed the connection.
    pub(crate) async fn next(&mut self) -> Result<Option<Packet>, AdbError> {
        loop {
            let id = match self.0.read_u8().await {
                Ok(id) => id,
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(error) => return Err(error.into()),
            };
            let length = self.0.read_u32_le().await? as usize;
            if length > LARGEST_PACKET {
                return Err(AdbError::Protocol);
            }
            let mut content = vec![0; length];
            self.0.read_exact(&mut content).await?;
            match id {
                STDOUT => return Ok(Some(Packet::Out(content))),
                STDERR => return Ok(Some(Packet::Error(content))),
                EXIT => {
                    let code = content.first().copied().unwrap_or(u8::MAX);
                    return Ok(Some(Packet::Exit(code)));
                }
                _ => {}
            }
        }
    }

    pub(crate) async fn write(&mut self, input: &[u8]) -> Result<(), AdbError> {
        let length = u32::try_from(input.len()).map_err(|_| AdbError::Protocol)?;
        let mut packet = Vec::with_capacity(input.len() + 5);
        packet.push(STDIN);
        packet.extend_from_slice(&length.to_le_bytes());
        packet.extend_from_slice(input);
        Ok(self.0.get_mut().write_all(&packet).await?)
    }

    pub(super) async fn output(mut self, largest: usize) -> Result<Output, AdbError> {
        let mut output = Output::default();
        while let Some(packet) = self.next().await? {
            match packet {
                Packet::Out(content) => output.out.extend_from_slice(&content),
                Packet::Error(content) => output.errors.extend_from_slice(&content),
                Packet::Exit(code) => {
                    output.code = code;
                    return Ok(output);
                }
            }
            if output.out.len() + output.errors.len() > largest {
                return Err(AdbError::Protocol);
            }
        }
        // The connection ended before the command did.
        Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into())
    }
}

/// One word for the shell of a device, whatever is in it.
pub(crate) fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_word_stays_one_word() {
        assert_eq!(super::quoted("it's; rm -rf /"), r"'it'\''s; rm -rf /'");
        assert_eq!(super::quoted(""), "''");
    }
}
