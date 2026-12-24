//! Length-prefixed (u32 LE + JSON body) framing over async streams.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{IpcError, Result};
use crate::protocol::{Request, Response};

/// Soft upper bound to reject runaway frames.
pub const MAX_FRAME_BYTES: u32 = 4 * 1024 * 1024;

pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, body: &[u8]) -> Result<()> {
    if body.len() > MAX_FRAME_BYTES as usize {
        return Err(IpcError::Protocol(format!(
            "frame too large: {} bytes",
            body.len()
        )));
    }
    let len = body.len() as u32;
    writer.write_all(&len.to_le_bytes()).await?;
    writer.write_all(body).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(IpcError::ConnectionClosed);
        }
        Err(e) => return Err(IpcError::Io(e)),
    }
    let len = u32::from_le_bytes(len_buf);
    if len == 0 {
        return Err(IpcError::Protocol("empty frame".into()));
    }
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::Protocol(format!(
            "frame length {len} exceeds limit"
        )));
    }
    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf).await?;
    Ok(buf)
}

pub async fn write_request<W: AsyncWrite + Unpin>(writer: &mut W, req: &Request) -> Result<()> {
    let body = serde_json::to_vec(req)?;
    write_frame(writer, &body).await
}

pub async fn read_request<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Request> {
    let body = read_frame(reader).await?;
    let req: Request = serde_json::from_slice(&body)
        .map_err(|e| IpcError::Validation(format!("malformed request JSON: {e}")))?;
    req.validate().map_err(IpcError::Validation)?;
    Ok(req)
}

pub async fn write_response<W: AsyncWrite + Unpin>(writer: &mut W, resp: &Response) -> Result<()> {
    let body = serde_json::to_vec(resp)?;
    write_frame(writer, &body).await
}

pub async fn read_response<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Response> {
    let body = read_frame(reader).await?;
    let resp: Response = serde_json::from_slice(&body)?;
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn request_response_roundtrip() {
        let (mut client, mut server) = duplex(4096);
        let req = Request::Status;
        write_request(&mut client, &req).await.unwrap();
        let got = read_request(&mut server).await.unwrap();
        assert_eq!(got, Request::Status);

        let resp = Response::ok("hi");
        write_response(&mut server, &resp).await.unwrap();
        let got = read_response(&mut client).await.unwrap();
        assert_eq!(got, Response::ok("hi"));
    }

    #[tokio::test]
    async fn rejects_malformed_json() {
        let (mut client, mut server) = duplex(4096);
        write_frame(&mut client, b"{not-json").await.unwrap();
        let err = read_request(&mut server).await.unwrap_err();
        assert!(matches!(err, IpcError::Validation(_)));
    }
}
