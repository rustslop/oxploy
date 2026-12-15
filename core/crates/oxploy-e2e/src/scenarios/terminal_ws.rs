//! WebSocket helpers shared by the terminal scenarios of P11.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::Failure;
use crate::api::ApiClient;

/// A live WebSocket to the server under test.
pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Connect to `url` with the session cookie.
///
/// # Errors
///
/// When the handshake times out or is refused.
pub async fn connect(url: &str, cookie: &str) -> Result<Socket, String> {
    let mut request = url.into_client_request().map_err(|error| error.to_string())?;
    request
        .headers_mut()
        .insert("cookie", http::HeaderValue::from_str(cookie).map_err(|error| error.to_string())?);
    let (socket, _response) =
        tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async(request))
            .await
            .map_err(|_| String::from("the WebSocket handshake timed out"))?
            .map_err(|error| error.to_string())?;
    Ok(socket)
}

/// Send `text` as one text frame.
///
/// # Errors
///
/// When the socket cannot take it.
pub async fn send(socket: &mut Socket, text: &str) -> Result<(), String> {
    socket.send(Message::Text(text.to_owned().into())).await.map_err(|error| error.to_string())
}

/// Read until the received output contains `needle` or `wait` passes. Returns
/// everything received; an error only when the socket itself failed.
///
/// # Errors
///
/// When the socket fails while reading.
pub async fn read_until(
    socket: &mut Socket,
    needle: &str,
    wait: Duration,
) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + wait;
    let mut received = String::new();
    while !received.contains(needle) {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => received.push_str(&text),
            Ok(Some(Ok(Message::Binary(bytes)))) => {
                received.push_str(&String::from_utf8_lossy(&bytes));
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(error))) => {
                return Err(format!("the socket failed: {error}; received {received:?}"));
            }
            Ok(None) | Err(_) => break,
        }
    }
    Ok(received)
}

/// Close the socket.
///
/// # Errors
///
/// When the close frame cannot be sent; the socket is dropped either way.
pub async fn close(mut socket: Socket) -> Result<(), String> {
    socket.close(None).await.map_err(|error| error.to_string())
}

/// Connect to `url`, send `send` when given, collect output until `needle`
/// or `wait` passes, and close the socket.
///
/// # Errors
///
/// When the handshake or a frame fails.
pub async fn until(
    url: &str,
    cookie: &str,
    send: Option<&str>,
    needle: &str,
    wait: Duration,
) -> Result<String, String> {
    let mut socket = connect(url, cookie).await?;
    if let Some(text) = send {
        super::terminal_ws::send(&mut socket, text).await?;
    }
    let received = read_until(&mut socket, needle, wait).await?;
    let _ = close(socket).await;
    Ok(received)
}

/// Every audit-log row of `action`, newest first, up to 200.
///
/// # Errors
///
/// When the route does not answer 200 with a page.
pub async fn audit_rows(api: &ApiClient, action: &str) -> Result<Vec<Value>, Failure> {
    let answer = api.get(&format!("audit-logs?action={action}&per_page=200")).await?;
    if answer.code() != 200 {
        return Err(Failure::new(format!(
            "GET audit-logs?action={action} answered {}",
            answer.problem()
        )));
    }
    let body: Value = answer.decode()?;
    Ok(body["data"].as_array().cloned().unwrap_or_default())
}

/// Wait up to ten seconds for an audit-log row of `action` whose JSON text
/// holds `needle`.
///
/// # Errors
///
/// When the route cannot be read.
pub async fn wait_audit_row(
    api: &ApiClient,
    action: &str,
    needle: &str,
) -> Result<Option<Value>, Failure> {
    for _ in 0..40 {
        let rows = audit_rows(api, action).await?;
        if let Some(row) = rows.into_iter().find(|row| row.to_string().contains(needle)) {
            return Ok(Some(row));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Ok(None)
}
