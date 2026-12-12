//! The only module allowed to touch Ply networking.
//!
//! Everything above this boundary speaks [`NetClient`], `ClientMessage` and
//! [`NetEvent`]; swapping Ply's transport for another one touches this file
//! only.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use ply_engine::net::{self, WsMessage};

use minitank_core::protocol::messages::{ClientMessage, ServerMessage};

use super::codec;

/// Handle for one in-flight HTTP request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReqId(pub u64);

#[derive(Debug, Clone)]
pub struct HttpError {
    pub status: Option<u16>,
    pub message: String,
}

#[derive(Debug)]
pub enum NetEvent {
    HttpOk(ReqId, Vec<u8>),
    HttpErr(ReqId, HttpError),
    Connected,
    Message {
        message: Box<ServerMessage>,
        bytes: usize,
    },
    Closed,
    Error(String),
}

/// Unique request-id prefix per client instance: Ply's network manager keys
/// requests by string id globally, so two clients in one process must not
/// collide.
static CLIENT_INSTANCES: AtomicU64 = AtomicU64::new(0);

pub struct NetClient {
    base_url: String,
    prefix: String,
    next_id: u64,
    pending: HashMap<u64, String>,
    ws_id: Option<String>,
    ws_closed: bool,
    /// Size of the last decoded WebSocket message, for the M0 spike report.
    pub last_message_bytes: usize,
}

impl NetClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let instance = CLIENT_INSTANCES.fetch_add(1, Ordering::Relaxed);
        Self {
            base_url: base_url.into(),
            prefix: format!("mt{instance}"),
            next_id: 0,
            pending: HashMap::new(),
            ws_id: None,
            ws_closed: false,
            last_message_bytes: 0,
        }
    }

    pub fn register(&mut self, user: &str, pass: &str) -> ReqId {
        let body = serde_json::json!({ "username": user, "password": pass }).to_string();
        self.post("/auth/register", Some(&body), None)
    }

    pub fn login(&mut self, user: &str, pass: &str) -> ReqId {
        let body = serde_json::json!({ "username": user, "password": pass }).to_string();
        self.post("/auth/login", Some(&body), None)
    }

    pub fn ws_ticket(&mut self, token: &str) -> ReqId {
        self.post("/auth/ws-ticket", None, Some(token))
    }

    /// Exchange a refresh token for a new access/refresh pair.
    pub fn refresh(&mut self, refresh_token: &str) -> ReqId {
        let body = serde_json::json!({ "refresh_token": refresh_token }).to_string();
        self.post("/auth/refresh", Some(&body), None)
    }

    /// Revoke the session behind a refresh token (logout).
    pub fn logout(&mut self, refresh_token: &str) -> ReqId {
        let body = serde_json::json!({ "refresh_token": refresh_token }).to_string();
        self.post("/auth/logout", Some(&body), None)
    }

    /// Open a WebSocket for `ticket`. Each call uses a fresh connection id;
    /// any previous socket is closed first.
    pub fn connect(&mut self, ticket: &str) {
        self.close();

        self.next_id += 1;
        let id = format!("{}-ws-{}", self.prefix, self.next_id);
        let base = self.base_url.trim_end_matches('/');
        let url = format!("{}/ws?ticket={ticket}", ws_base(base));

        net::ws_connect(&id, &url, |config| config);

        self.ws_id = Some(id);
        self.ws_closed = false;
    }

    pub fn send(&mut self, msg: &ClientMessage) {
        let Some(ws_id) = &self.ws_id else {
            return;
        };
        if let Some(socket) = net::ws(ws_id) {
            socket.send_text(&codec::encode_client(msg));
        }
    }

    /// Drain every HTTP result and WebSocket message that arrived since the
    /// last call.
    pub fn poll(&mut self) -> Vec<NetEvent> {
        let mut events = Vec::new();

        let ids: Vec<u64> = self.pending.keys().copied().collect();
        for id in ids {
            let Some(net_id) = self.pending.get(&id).cloned() else {
                continue;
            };
            let Some(request) = net::request(&net_id) else {
                self.pending.remove(&id);
                events.push(NetEvent::HttpErr(
                    ReqId(id),
                    HttpError {
                        status: None,
                        message: "request was dropped by the network manager".to_string(),
                    },
                ));
                continue;
            };

            match request.response() {
                None => {}
                Some(Ok(response)) => {
                    self.pending.remove(&id);
                    let status = response.status();
                    let body = response.bytes().to_vec();
                    if (200..300).contains(&status) {
                        events.push(NetEvent::HttpOk(ReqId(id), body));
                    } else {
                        events.push(NetEvent::HttpErr(
                            ReqId(id),
                            HttpError {
                                status: Some(status),
                                message: response.text().to_string(),
                            },
                        ));
                    }
                }
                Some(Err(message)) => {
                    self.pending.remove(&id);
                    events.push(NetEvent::HttpErr(
                        ReqId(id),
                        HttpError {
                            status: None,
                            message,
                        },
                    ));
                }
            }
        }

        let Some(ws_id) = self.ws_id.clone() else {
            return events;
        };
        let Some(socket) = net::ws(&ws_id) else {
            return events;
        };
        let mut closed = false;
        while let Some(message) = socket.recv() {
            match message {
                WsMessage::Connected => events.push(NetEvent::Connected),
                WsMessage::Text(text) => {
                    self.last_message_bytes = text.len();
                    decode_into(&mut events, &text, text.len());
                }
                WsMessage::Binary(bytes) => {
                    self.last_message_bytes = bytes.len();
                    decode_into(&mut events, &String::from_utf8_lossy(&bytes), bytes.len());
                }
                WsMessage::Error(message) => {
                    // A transport error leaves the socket unusable. Report it
                    // and close the connection exactly once.
                    events.push(NetEvent::Error(message));
                    closed = true;
                }
                WsMessage::Closed => closed = true,
            }
        }
        if closed && !self.ws_closed {
            self.ws_closed = true;
            events.push(NetEvent::Closed);
        }

        events
    }

    pub fn close(&mut self) {
        if let Some(ws_id) = self.ws_id.take()
            && let Some(socket) = net::ws(&ws_id)
        {
            socket.close();
        }
        self.ws_closed = true;

        let pending: Vec<String> = self.pending.drain().map(|(_, id)| id).collect();
        for net_id in pending {
            if let Some(request) = net::request(&net_id) {
                request.cancel();
            }
        }
    }

    fn post(&mut self, path: &str, body: Option<&str>, bearer: Option<&str>) -> ReqId {
        self.next_id += 1;
        let id = self.next_id;
        let net_id = format!("{}-http-{id}", self.prefix);
        let url = format!("{}{path}", self.base_url.trim_end_matches('/'));
        let body = body.map(str::to_owned);
        let bearer = bearer.map(str::to_owned);

        net::post(&net_id, &url, move |config| {
            let mut config = config;
            if let Some(token) = &bearer {
                config = config.header("authorization", &format!("Bearer {token}"));
            }
            if let Some(body) = &body {
                config = config.header("content-type", "application/json").body(body);
            }
            config
        });

        self.pending.insert(id, net_id);
        ReqId(id)
    }
}

fn decode_into(events: &mut Vec<NetEvent>, text: &str, bytes: usize) {
    if let Some(message) = codec::decode_server(text) {
        events.push(NetEvent::Message {
            message: Box::new(message),
            bytes,
        });
    }
}

fn ws_base(http_base: &str) -> String {
    if let Some(rest) = http_base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = http_base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        http_base.to_string()
    }
}
