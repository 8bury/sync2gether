pub mod guest;
pub mod host;

pub use guest::{GuestEvent, GuestFatal, GuestLink, RETRY_MS};
pub use host::{HostEvent, HostFatal, HostLink, MAX_WRONG_CODES, SocketCommand};
