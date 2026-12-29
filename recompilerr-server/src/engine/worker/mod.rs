//! Isolated builds. The server (`worker_runner`) gives each job to a separate container
//! (`supervisor`), which runs it in a child process (`build_job`). They only share a folder
//! (`worker_layout`). That container has no network: its traffic goes through `egress_proxy`, and
//! the requests to the AI model through `model_gateway`, which adds the token.
//!
//! Everything that comes from the worker is untrusted. See `SECURITY.md`.

pub mod build_job;
pub mod egress_proxy;
pub mod gateway_usage;
pub mod memory_watch;
pub mod message_io;
pub mod model_gateway;
pub mod public_address;
pub mod server_message;
pub mod socket_bridge;
pub mod supervisor;
pub mod worker_build;
pub mod worker_event;
pub mod worker_layout;
pub mod worker_message;
pub mod worker_runner;
pub mod worker_session;
pub mod worker_timings;
