//! One JSON message per line, with a size limit.

use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Longer lines of output are cut before they are sent.
pub const MAX_OUTPUT_LINE_BYTES: usize = 64 * 1024;
/// Enough for the longest line of output when all of it has to be escaped
pub const MAX_MESSAGE_BYTES: u64 = 512 * 1024;

/// Returns `None` at the end. After an error the rest cannot be read either. Not cancel safe.
pub async fn read_message<R, T>(reader: &mut R) -> Option<Result<T, String>>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut line = Vec::new();
    match reader.take(MAX_MESSAGE_BYTES).read_until(b'\n', &mut line).await {
        Ok(0) => None,
        Ok(_) if line.last() != Some(&b'\n') => Some(Err("message cut or too long".to_string())),
        Ok(_) => Some(serde_json::from_slice(&line).map_err(|e| format!("invalid message: {}", e))),
        Err(e) => Some(Err(e.to_string())),
    }
}

pub async fn write_message<W, T>(writer: &mut W, message: &T) -> std::io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}

pub fn cut_line(line: &str) -> &str {
    &line[..line.floor_char_boundary(MAX_OUTPUT_LINE_BYTES)]
}
