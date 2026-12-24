use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::AdbError;

/// Sends a request and waits for the server's OKAY.
pub(super) async fn ask(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    service: &str,
) -> Result<(), AdbError> {
    let length = u16::try_from(service.len()).map_err(|_| AdbError::Protocol)?;
    let request = format!("{length:04x}{service}");
    stream.write_all(request.as_bytes()).await?;
    let mut status = [0; 4];
    stream.read_exact(&mut status).await?;
    match &status {
        b"OKAY" => Ok(()),
        b"FAIL" => Err(AdbError::Refused(text(stream).await?)),
        _ => Err(AdbError::Protocol),
    }
}

/// A text with its length in four hexadecimal digits before it.
pub(super) async fn text(stream: &mut (impl AsyncRead + Unpin)) -> Result<String, AdbError> {
    let mut length = [0; 4];
    stream.read_exact(&mut length).await?;
    let length = std::str::from_utf8(&length)
        .ok()
        .and_then(|digits| u16::from_str_radix(digits, 16).ok())
        .ok_or(AdbError::Protocol)?;
    let mut text = vec![0; usize::from(length)];
    stream.read_exact(&mut text).await?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}
