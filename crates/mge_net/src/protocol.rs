//! What goes over the wire, written with postcard.

use std::time::Duration;

use renet::{ChannelConfig, ConnectionConfig, SendType};
use serde::{Deserialize, Serialize};

use crate::NetId;

/// Arrives, in order: joining, spawning, despawning, messages that must not be lost.
pub const RELIABLE: u8 = 0;
/// The state of the world, only the newest counts.
pub const STATE: u8 = 1;
/// Messages that may be lost, like the input of a frame.
pub const LOOSE: u8 = 2;

/// Bytes of values one state message carries, so that it fits in one packet.
pub const PART: usize = 1000;

/// What both sides talk in, without the part a game adds.
pub const VERSION: u64 = 1;

pub fn connection() -> ConnectionConfig {
    let channels = vec![
        ChannelConfig {
            channel_id: RELIABLE,
            // a join carries the whole state
            max_memory_usage_bytes: 64 * 1024 * 1024,
            send_type: SendType::ReliableOrdered {
                resend_time: Duration::from_millis(200),
            },
        },
        ChannelConfig {
            channel_id: STATE,
            max_memory_usage_bytes: 8 * 1024 * 1024,
            send_type: SendType::Unreliable,
        },
        ChannelConfig {
            channel_id: LOOSE,
            max_memory_usage_bytes: 2 * 1024 * 1024,
            send_type: SendType::Unreliable,
        },
    ];
    ConnectionConfig {
        available_bytes_per_tick: 256 * 1024,
        server_channels_config: channels.clone(),
        client_channels_config: channels,
    }
}

/// One component of one entity as bytes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Value {
    pub id: NetId,
    /// Which replicated component, by the order they were registered in.
    pub kind: u16,
    pub bytes: Vec<u8>,
}

/// Values the server sends. A client that got every part of a tick has all
/// that changed up to it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct State {
    pub tick: u32,
    pub part: u16,
    pub parts: u16,
    pub values: Vec<Value>,
}

/// Server to client, reliable.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Down {
    Welcome {
        client: u64,
        tick: u32,
        /// Seconds between two ticks of the server.
        step: f32,
        /// The maps the server has open, by name.
        maps: Vec<String>,
    },
    Refused(String),
    Spawn {
        id: u32,
        prefab: String,
    },
    Despawn(NetId),
    Remove {
        id: NetId,
        kind: u16,
    },
    State(State),
    Message {
        kind: u16,
        bytes: Vec<u8>,
    },
}

/// Server to client, may be lost.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum LooseDown {
    Message { kind: u16, bytes: Vec<u8> },
}

/// Client to server, reliable.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Up {
    Hello { version: u64, protocol: u64 },
    Message { kind: u16, bytes: Vec<u8> },
}

/// Client to server, may be lost.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum LooseUp {
    /// Every part of this tick arrived.
    Ack(u32),
    Message {
        kind: u16,
        bytes: Vec<u8>,
    },
}

pub fn encode<T: Serialize>(value: &T) -> Vec<u8> {
    // these types always serialize
    postcard::to_allocvec(value).unwrap_or_default()
}

pub fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Option<T> {
    postcard::from_bytes(bytes).ok()
}

/// A number for a name, the same on every machine and in every build.
pub fn hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
