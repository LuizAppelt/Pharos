//! Local loopback HTTP+JSON IPC server (`127.0.0.1:47821`).
//!
//! Routes:
//! - `GET  /v1/health`
//! - `POST /v1/hook/event`        -> [`HookEventPayload`]
//! - `POST /v1/hook/permission`   -> [`PermissionRequestPayload`] (blocks until decided)
//! - `GET  /v1/sessions`          -> [`SessionsListResponse`]
//! - `GET  /v1/permissions`       -> `{ "pending": [PermissionPrompt] }`
//! - `POST /v1/sessions/resolve`  -> [`ResolvePermissionPayload`]
//! - `POST /v1/sessions/focus`    -> [`SessionIdPayload`]
//! - `POST /v1/sessions/dismiss`  -> [`SessionIdPayload`]
//!
//! Browser requests (any `Origin` / `Sec-Fetch-*` header) are rejected and POSTs must be
//! `application/json`, so web pages cannot CSRF-approve commands on localhost.

use crate::http_wire::{
    read_async_http_request, write_async_http_response, RawHttpRequest, RawHttpResponse,
};
use crate::state::AgentHub;
use crate::types::*;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::io;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};
use tokio::sync::watch;
use tokio::task::JoinHandle;

const KNOWN_PATHS: &[&str] = &[
    "/v1/health",
    "/v1/hook/event",
    "/v1/hook/permission",
    "/v1/sessions",
    "/v1/permissions",
    "/v1/sessions/resolve",
    "/v1/sessions/focus",
    "/v1/sessions/dismiss",
];

const KEEP_ALIVE_IDLE: Duration = Duration::from_secs(60);

/// Handle to a running IPC server. **Dropping it stops the server**; call
/// [`IpcServerHandle::detach`] to keep it running for the life of the process.
pub struct IpcServerHandle {
    local_addr: SocketAddr,
    shutdown_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl IpcServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Stops accepting connections and waits for the accept loop to exit.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(t) = self.task.take() {
            let _ = t.await;
        }
    }

    /// Keeps the server running until process exit.
    pub fn detach(self) {
        std::mem::forget(self);
    }
}

impl Drop for IpcServerHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// Binds and starts the IPC server on `addr` (use `"127.0.0.1:0"` for an ephemeral port).
pub async fn start_ipc_server<A: ToSocketAddrs>(
    hub: AgentHub,
    addr: A,
) -> io::Result<IpcServerHandle> {
    let listener = TcpListener::bind(addr).await?;
    let local_addr = listener.local_addr()?;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(accept_loop(listener, hub, shutdown_rx));
    Ok(IpcServerHandle {
        local_addr,
        shutdown_tx,
        task: Some(task),
    })
}

/// Starts the IPC server on the default `127.0.0.1:47821`.
pub async fn start_default_ipc_server(hub: AgentHub) -> io::Result<IpcServerHandle> {
    start_ipc_server(hub, DEFAULT_IPC_ADDR).await
}

async fn accept_loop(listener: TcpListener, hub: AgentHub, mut shutdown_rx: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    if !peer.ip().is_loopback() {
                        continue;
                    }
                    let hub = hub.clone();
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, hub).await;
                    });
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    }
}

async fn handle_connection(stream: TcpStream, hub: AgentHub) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let (rd, mut wr) = stream.into_split();
    let mut reader = BufReader::new(rd);
    loop {
        let req = match tokio::time::timeout(
            KEEP_ALIVE_IDLE,
            read_async_http_request(&mut reader, &mut wr),
        )
        .await
        {
            Err(_) => return Ok(()),
            Ok(Ok(Some(r))) => r,
            Ok(Ok(None)) => return Ok(()),
            Ok(Err(e)) => {
                let resp = RawHttpResponse::error_json(400, &e.to_string());
                let _ = write_async_http_response(&mut wr, &resp, true).await;
                return Ok(());
            }
        };
        let close = req.wants_close();
        let resp = route_request(&hub, req).await;
        write_async_http_response(&mut wr, &resp, close).await?;
        if close {
            return Ok(());
        }
    }
}

fn reject_browser_request(req: &RawHttpRequest) -> Option<RawHttpResponse> {
    if req.headers.contains_key("origin")
        || req.headers.contains_key("sec-fetch-mode")
        || req.headers.contains_key("sec-fetch-site")
    {
        return Some(RawHttpResponse::error_json(
            403,
            "browser-originated requests are not allowed",
        ));
    }
    if req.method == "POST" {
        let json_ct = req
            .headers
            .get("content-type")
            .map(|v| v.to_ascii_lowercase().starts_with("application/json"))
            .unwrap_or(false);
        if !json_ct {
            return Some(RawHttpResponse::error_json(
                415,
                "Content-Type must be application/json",
            ));
        }
    }
    None
}

fn parse_body<T: DeserializeOwned>(body: &[u8]) -> Result<T, RawHttpResponse> {
    serde_json::from_slice(body)
        .map_err(|e| RawHttpResponse::error_json(400, &format!("invalid JSON body: {e}")))
}

/// Parses `"allow"`/`"deny"` (and synonyms) into a [`PermissionDecision`].
pub fn parse_decision(decision: &str, reason: Option<&str>) -> Option<PermissionDecision> {
    match decision.trim().to_ascii_lowercase().as_str() {
        "allow" | "approve" | "approved" | "yes" | "accept" => Some(PermissionDecision::Allow),
        "deny" | "reject" | "block" | "no" | "denied" => Some(PermissionDecision::deny(
            reason
                .filter(|r| !r.trim().is_empty())
                .unwrap_or("Denied via Ilha"),
        )),
        _ => None,
    }
}

/// Routes one parsed request (exposed for in-process testing).
pub async fn route_request(hub: &AgentHub, req: RawHttpRequest) -> RawHttpResponse {
    if let Some(resp) = reject_browser_request(&req) {
        return resp;
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1/health") => RawHttpResponse::json(
            200,
            &json!({ "ok": true, "service": "ilha-agents", "version": env!("CARGO_PKG_VERSION") }),
        ),
        ("POST", "/v1/hook/event") => match parse_body::<HookEventPayload>(&req.body) {
            Ok(ev) => {
                let h = hub.clone();
                match tokio::task::spawn_blocking(move || h.apply_event(ev)).await {
                    Ok(session) => RawHttpResponse::json(200, &json!({ "ok": true, "session": session })),
                    Err(_) => RawHttpResponse::error_json(500, "event processing failed"),
                }
            }
            Err(resp) => resp,
        },
        ("POST", "/v1/hook/permission") => match parse_body::<PermissionRequestPayload>(&req.body) {
            Ok(p) => RawHttpResponse::json(200, &hub.request_permission(p).await),
            Err(resp) => resp,
        },
        ("GET", "/v1/sessions") => RawHttpResponse::json(
            200,
            &SessionsListResponse {
                sessions: hub.sessions(),
            },
        ),
        ("GET", "/v1/permissions") => {
            RawHttpResponse::json(200, &json!({ "pending": hub.pending_permissions() }))
        }
        ("POST", "/v1/sessions/resolve") => match parse_body::<ResolvePermissionPayload>(&req.body) {
            Ok(p) => match parse_decision(&p.decision, p.reason.as_deref()) {
                None => RawHttpResponse::error_json(400, "decision must be \"allow\" or \"deny\""),
                Some(d) => {
                    if hub.resolve_permission(&p.request_id, d) {
                        RawHttpResponse::json(200, &json!({ "resolved": true }))
                    } else {
                        RawHttpResponse::json(
                            404,
                            &json!({ "resolved": false, "error": "no pending permission request" }),
                        )
                    }
                }
            },
            Err(resp) => resp,
        },
        ("POST", "/v1/sessions/focus") => match parse_body::<SessionIdPayload>(&req.body) {
            Ok(p) => {
                let h = hub.clone();
                match tokio::task::spawn_blocking(move || h.focus_session(&p.session_id)).await {
                    Ok(Ok(m)) => RawHttpResponse::json(200, &json!({ "focused": true, "window": m })),
                    Ok(Err(e)) => RawHttpResponse::json(
                        404,
                        &json!({ "focused": false, "error": e.to_string() }),
                    ),
                    Err(_) => RawHttpResponse::error_json(500, "focus task failed"),
                }
            }
            Err(resp) => resp,
        },
        ("POST", "/v1/sessions/dismiss") => match parse_body::<SessionIdPayload>(&req.body) {
            Ok(p) => RawHttpResponse::json(
                200,
                &json!({ "dismissed": hub.dismiss_session(&p.session_id) }),
            ),
            Err(resp) => resp,
        },
        (_, p) if KNOWN_PATHS.contains(&p) => RawHttpResponse::error_json(405, "method not allowed"),
        _ => RawHttpResponse::error_json(404, "not found"),
    }
}
