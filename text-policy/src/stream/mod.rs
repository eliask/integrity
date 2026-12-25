//! Streaming ingress decoding and single-pass measurement.
//!
//! Every streaming type operates with zero heap allocations on valid UTF-8 and produces counts
//! and encoding failure spans invariant across arbitrary chunk boundaries.

mod decoder;
mod measure;
pub(crate) mod repairs;

pub use crate::inspection::review::ReviewStream;
pub(crate) use decoder::DecodeError;
pub use decoder::{StreamDecoder, StreamEncoding, StreamEncodingFailure};
pub use measure::{MeasureCounts, MeasureStream};
