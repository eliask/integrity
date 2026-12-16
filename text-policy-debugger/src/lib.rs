//! Protocol `0.1` WASM and native debugger engine bridge over `bounded-unicode` and `text-policy`.
#![deny(unsafe_code)]

mod anatomy_bridge;
mod catalogue;
mod codec;
pub mod generated_catalogue;
mod ops;
mod policy_bridge;
#[allow(unsafe_code)]
pub mod wasm_abi;

pub use catalogue::demo_catalogue_json;
pub use codec::{
    MAX_FRAME_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_SPECIMEN_BYTES, MAX_SPECIMEN_UTF16_UNITS,
    PROTOCOL_FAMILY, PROTOCOL_MAJOR, PROTOCOL_MINOR,
};
pub use ops::{DemoEngine, EngineReply, OutboundBuffer};
