//! Public operation identity and shared types over the MessagePack compatibility ABI.
use serde::{Serialize, de::DeserializeOwned};

pub trait Operation {
    const NAME: &'static str;
    type Input: Serialize + DeserializeOwned;
    type Output: Serialize + DeserializeOwned;
}
