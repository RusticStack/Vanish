//! The part of adb's file protocol that writes a file.

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::AdbError;

const LARGEST_CHUNK: usize = 64 << 10;
const FILE_READABLE: u32 = 0o100_644;

fn head(id: [u8; 4], value: usize) -> Result<[u8; 8], AdbError> {
    let value = u32::try_from(value).map_err(|_| AdbError::Protocol)?;
    let mut head = [0; 8];
    head[..4].copy_from_slice(&id);
    head[4..].copy_from_slice(&value.to_le_bytes());
    Ok(head)
}

pub(super) async fn send(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    content: &[u8],
    path: &str,
) -> Result<(), AdbError> {
    let target = format!("{path},{FILE_READABLE}");
    stream.write_all(&head(*b"SEND", target.len())?).await?;
    stream.write_all(target.as_bytes()).await?;
    for chunk in content.chunks(LARGEST_CHUNK) {
        stream.write_all(&head(*b"DATA", chunk.len())?).await?;
        stream.write_all(chunk).await?;
    }
    // The time of the last change, which nobody reads here.
    stream.write_all(&head(*b"DONE", 0)?).await?;
    let mut answer = [0; 8];
    stream.read_exact(&mut answer).await?;
    let [id @ .., a, b, c, d] = answer;
    if id == *b"OKAY" {
        return Ok(());
    }
    if id != *b"FAIL" {
        return Err(AdbError::Protocol);
    }
    let length = u32::from_le_bytes([a, b, c, d]).min(4096);
    let mut reason = vec![0; length as usize];
    stream.read_exact(&mut reason).await?;
    Err(AdbError::Refused(
        String::from_utf8_lossy(&reason).into_owned(),
    ))
}
