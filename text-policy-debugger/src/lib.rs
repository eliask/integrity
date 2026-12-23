//! Protocol `0.5` WASM and native debugger engine bridge over `bounded-unicode` and `text-policy`.
#![deny(unsafe_code)]

mod anatomy_bridge;
mod catalogue;
mod clean_bridge;
mod codec;
pub mod generated_catalogue;
// The JSON reader and writer and SHA-256 of text-policy, which keeps them out of its public API.
#[allow(dead_code)]
#[path = "../../text-policy/src/json.rs"]
mod json;
mod ops;
mod policy_bridge;
// Shared with the inspector, so a policy gets one label in both; each uses one detail level.
#[allow(dead_code)]
#[path = "../../text-policy/src/policy_label.rs"]
mod policy_label;
// The JSON form of admission and inspection records, shared with the inspector and the C library.
#[allow(dead_code)]
#[path = "../../text-policy/src/records.rs"]
mod records;
#[allow(dead_code)]
#[path = "../../text-policy/src/sha256.rs"]
mod sha256;
#[allow(unsafe_code)]
pub mod wasm_abi;

pub use catalogue::demo_catalogue_json;
pub use codec::{
    CORE_OPTIONS, MAX_FRAME_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_SPECIMEN_BYTES,
    MAX_SPECIMEN_UTF16_UNITS, PROTOCOL_FAMILY, PROTOCOL_MAJOR, PROTOCOL_MINOR,
};
pub use ops::{DemoEngine, EngineReply, MAX_RETAINED_RUN_BYTES, OutboundBuffer};
