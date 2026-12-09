//! Effect runner: the only place that performs I/O for the app.

use crate::net::client::NetClient;
use crate::platform::storage::PlatformStorage;

use super::action::{Action, Effect};
use super::state::{AppState, PendingRequest};

/// Execute effects, returning actions that must be reduced (e.g. the request
/// id that the network layer just assigned).
pub async fn run(
    effects: Vec<Effect>,
    net: &mut NetClient,
    state: &AppState,
    storage: Option<&PlatformStorage>,
) -> Vec<Action> {
    let mut actions = Vec::new();
    for effect in effects {
        match effect {
            Effect::Register { username, password } => {
                let id = net.register(&username, &password);
                actions.push(Action::RequestStarted {
                    id,
                    request: PendingRequest::Auth { register: true },
                });
            }
            Effect::Login { username, password } => {
                let id = net.login(&username, &password);
                actions.push(Action::RequestStarted {
                    id,
                    request: PendingRequest::Auth { register: false },
                });
            }
            Effect::FetchTicket => {
                if let Some(session) = &state.session {
                    let id = net.ws_ticket(&session.token);
                    actions.push(Action::RequestStarted {
                        id,
                        request: PendingRequest::Ticket,
                    });
                }
            }
            Effect::Connect { ticket } => net.connect(&ticket),
            Effect::Send(message) => net.send(&message),
            Effect::CloseSocket => net.close(),
            Effect::Quit => {
                #[cfg(not(target_arch = "wasm32"))]
                std::process::exit(0);
            }
            Effect::PersistToken(token) => {
                if let Some(storage) = storage
                    && let Err(error) = storage.save_token(token.as_deref()).await
                {
                    actions.push(Action::Toast(format!(
                        "Could not save the session: {error}"
                    )));
                }
            }
        }
    }
    actions
}
