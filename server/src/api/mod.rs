pub(crate) mod accounts;
pub(crate) mod agent;
pub(crate) mod ask;
pub mod client;
pub(crate) mod compare;
pub(crate) mod construct;
mod event_hub;
pub(crate) mod guard;
pub(crate) mod harness;
pub(crate) mod health;
pub(crate) mod health_calls;
pub(crate) mod learn;
mod links;
pub(crate) mod machine;
pub(crate) mod node;
pub(crate) mod opt_in;
pub(crate) mod orchestra;
mod peer;
pub(crate) mod persona;
pub(crate) mod policy;
pub(crate) mod providers;
pub(crate) mod role;
pub mod schema;
mod server;
mod status;
mod subscriptions;
pub(crate) mod task;
pub(crate) mod transcript;
pub(crate) mod usage;
mod wait;

pub use event_hub::EventHub;
pub use server::ServerHandle;
pub(crate) use server::{api_method_name, start_server_with_stop_control};
pub use status::{read_runtime_status_at, RuntimeStatus};

use std::path::PathBuf;

use tokio::sync::mpsc;

use crate::api::schema::Request;

pub const SOCKET_PATH_ENV_VAR: &str = "HERDR_SOCKET_PATH";

pub(crate) fn request_changes_ui(request: &Request) -> bool {
    request.method.operation().changes_ui
}

pub struct ApiRequestMessage {
    pub request: Request,
    pub respond_to: std::sync::mpsc::Sender<String>,
    pub response_write_complete: Option<std::sync::mpsc::Receiver<()>>,
    /// How long it waits for the app thread. `None`: nobody measures it.
    pub(crate) queued: Option<health_calls::Queued>,
}

pub type ApiRequestSender = mpsc::UnboundedSender<ApiRequestMessage>;

pub fn socket_path() -> PathBuf {
    crate::session::active_api_socket_path()
}
