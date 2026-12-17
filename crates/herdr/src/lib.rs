//! A blocking client for herdr's Unix-socket API (protocol 22).
//!
//! herdr publishes no client library; this one follows herdr's own internal
//! `ApiClient`: one connection per request, one JSON line each way. Only the
//! methods specdev uses are typed.

mod client;
mod error;
mod server;
mod session;
mod socket;
mod types;

pub use client::{Client, PROTOCOL};
pub use error::{Error, Result, code};
pub use server::{herdr_binary, start_server};
pub use session::{delete_session, stop_session};
pub use socket::Target;
pub use types::{
    Agent, AgentStart, AgentStatus, Layout, LayoutApply, LayoutNode, Pane, Pong,
    Process, ProcessInfo, Snapshot, SplitDirection, Tab, Workspace,
    WorkspaceCreate, WorkspaceCreated,
};
