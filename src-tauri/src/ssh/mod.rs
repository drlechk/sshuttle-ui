#[cfg(unix)]
pub mod askpass;
pub mod config;
pub mod keys;
#[cfg(target_os = "macos")]
pub(crate) mod passphrase;
pub mod permissions;

pub use config::{parse_ssh_config, SshHostEntry};
pub use keys::{discover_keys, SshKeyInfo};
