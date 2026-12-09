use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize, specta::Type)]
pub struct NetworkService {
    pub name: String,
    pub regtype: String,
    pub address: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, specta::Type)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum NetworkServices {
    Idle,
    Disabled,
    Waiting,
    Unavailable,
    Ready { services: Vec<NetworkService> },
}
