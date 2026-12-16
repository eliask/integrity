use std::cmp::Ordering;
use std::fmt;

use bounded_unicode::Edition;

use crate::policy::{check_rule_feature_for_edition, field_accepts_parameters};
use crate::profile::repertoire::check_pack_feature;
use crate::{
    BomMode, BuildError, FieldId, IngressConfig, IngressMode, LimitBounds, Limits, PackId, PackSet,
    Repertoire, ResolvedPolicy, RuleAction, RuleEntry, RuleId, Stage, Unit, generated_properties,
};

/// Maximum integer representable in schema-1 policy documents (`2^53 - 1`).
pub const MAX_POLICY_INT: u64 = (1u64 << 53) - 1;

/// ASCII domain separator (including trailing NUL byte) for canonical policy digests.
pub const CANONICAL_POLICY_DIGEST_DOMAIN: &[u8] = b"text-policy-canonical-v1\0";

/// ASCII domain separator (including trailing NUL byte) for edition manifest digests.
pub const EDITION_MANIFEST_DIGEST_DOMAIN: &[u8] = b"text-policy-edition-manifest-v1\0";

// ============================================================================
// Pure-Rust FIPS 180-4 SHA-256
// ============================================================================

const SHA256_INIT: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// Streaming pure-Rust SHA-256 hasher (FIPS 180-4).
#[derive(Clone, Debug)]
pub struct Sha256 {
    state: [u32; 8],
    total_bytes: u64,
    buffer: [u8; 64],
    buffer_len: usize,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// Create a new SHA-256 hasher state.
    pub const fn new() -> Self {
        Self {
            state: SHA256_INIT,
            total_bytes: 0,
            buffer: [0u8; 64],
            buffer_len: 0,
        }
    }

    /// Feed bytes into the hasher.
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self
            .total_bytes
            .wrapping_add(u64::try_from(data.len()).unwrap_or(u64::MAX));

        if self.buffer_len > 0 {
            let need = 64 - self.buffer_len;
            if data.len() < need {
                if let Some(dst) = self
                    .buffer
                    .get_mut(self.buffer_len..self.buffer_len + data.len())
                {
                    dst.copy_from_slice(data);
                    self.buffer_len += data.len();
                }
                return;
            }
            if let (Some(head), Some(dst)) =
                (data.get(..need), self.buffer.get_mut(self.buffer_len..64))
            {
                dst.copy_from_slice(head);
            }
            let block = self.buffer;
            compress_block(&mut self.state, &block);
            self.buffer_len = 0;
            data = data.get(need..).unwrap_or(&[]);
        }

        let mut chunks = data.chunks_exact(64);
        for chunk in &mut chunks {
            if let Ok(block) = <[u8; 64]>::try_from(chunk) {
                compress_block(&mut self.state, &block);
            }
        }

        let rem = chunks.remainder();
        if !rem.is_empty()
            && let Some(dst) = self.buffer.get_mut(..rem.len())
        {
            dst.copy_from_slice(rem);
            self.buffer_len = rem.len();
        }
    }

    /// Finalize the hash and return the 32-byte digest.
    pub fn finalize(mut self) -> [u8; 32] {
        let total_bits = u128::from(self.total_bytes).wrapping_mul(8);
        let [_, _, _, _, _, _, _, _, b0, b1, b2, b3, b4, b5, b6, b7] = total_bits.to_be_bytes();
        let len_bytes = [b0, b1, b2, b3, b4, b5, b6, b7];

        if let Some(slot) = self.buffer.get_mut(self.buffer_len) {
            *slot = 0x80;
            self.buffer_len += 1;
        }

        if self.buffer_len > 56 {
            if let Some(rest) = self.buffer.get_mut(self.buffer_len..64) {
                rest.fill(0);
            }
            let block = self.buffer;
            compress_block(&mut self.state, &block);
            self.buffer_len = 0;
        }

        if let Some(pad) = self.buffer.get_mut(self.buffer_len..56) {
            pad.fill(0);
        }
        if let Some(len_dst) = self.buffer.get_mut(56..64) {
            len_dst.copy_from_slice(&len_bytes);
        }
        let block = self.buffer;
        compress_block(&mut self.state, &block);

        let mut out = [0u8; 32];
        for (word, chunk) in self.state.iter().zip(out.chunks_exact_mut(4)) {
            chunk.copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

impl fmt::Write for Sha256 {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.update(s.as_bytes());
        Ok(())
    }
}

#[inline]
fn word_at(w: &[u32; 64], idx: usize) -> u32 {
    w.get(idx).copied().unwrap_or(0)
}

fn compress_block(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (slot, chunk) in w.iter_mut().take(16).zip(block.chunks_exact(4)) {
        if let [b0, b1, b2, b3] = *chunk {
            *slot = u32::from_be_bytes([b0, b1, b2, b3]);
        }
    }

    for t in 16..64 {
        let w15 = word_at(&w, t - 15);
        let w2 = word_at(&w, t - 2);
        let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
        let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
        let val = word_at(&w, t - 16)
            .wrapping_add(s0)
            .wrapping_add(word_at(&w, t - 7))
            .wrapping_add(s1);
        if let Some(slot) = w.get_mut(t) {
            *slot = val;
        }
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;

    for (t, &k) in SHA256_K.iter().enumerate() {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(k)
            .wrapping_add(word_at(&w, t));
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    let [s0, s1, s2, s3, s4, s5, s6, s7] = *state;
    *state = [
        s0.wrapping_add(a),
        s1.wrapping_add(b),
        s2.wrapping_add(c),
        s3.wrapping_add(d),
        s4.wrapping_add(e),
        s5.wrapping_add(f),
        s6.wrapping_add(g),
        s7.wrapping_add(h),
    ];
}

/// Compute standard SHA-256 over `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

/// Format a 32-byte digest as 64 lowercase hexadecimal characters.
pub fn hex_digest(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &byte in digest {
        let hi = usize::from(byte >> 4);
        let lo = usize::from(byte & 0x0f);
        if let (Some(&c_hi), Some(&c_lo)) = (HEX.get(hi), HEX.get(lo)) {
            out.push(char::from(c_hi));
            out.push(char::from(c_lo));
        }
    }
    out
}

/// Compute standard SHA-256 over `data` as a 64-character lowercase hex string.
pub fn sha256_hex(data: &[u8]) -> String {
    hex_digest(&sha256(data))
}

fn domain_sha256(domain: &[u8], payload: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(payload);
    hasher.finalize()
}

/// Compute `SHA-256("text-policy-canonical-v1\0" || canonical_json)`.
pub fn canonical_policy_digest(canonical_json: &[u8]) -> [u8; 32] {
    domain_sha256(CANONICAL_POLICY_DIGEST_DOMAIN, canonical_json)
}

/// Compute `SHA-256("text-policy-canonical-v1\0" || canonical_json)` as lowercase hex.
pub fn canonical_policy_digest_hex(canonical_json: &[u8]) -> String {
    hex_digest(&canonical_policy_digest(canonical_json))
}

/// Compute `SHA-256("text-policy-edition-manifest-v1\0" || canonical_manifest_json)`.
pub fn edition_manifest_digest(canonical_manifest_json: &[u8]) -> [u8; 32] {
    domain_sha256(EDITION_MANIFEST_DIGEST_DOMAIN, canonical_manifest_json)
}

/// Compute `SHA-256("text-policy-edition-manifest-v1\0" || canonical_manifest_json)` as lowercase hex.
pub fn edition_manifest_digest_hex(canonical_manifest_json: &[u8]) -> String {
    hex_digest(&edition_manifest_digest(canonical_manifest_json))
}

// ============================================================================
// RFC 8785 (JCS) Ordering, Escaping, AST, and Strict Parser
// ============================================================================

/// Compare strings lexicographically by UTF-16 code unit sequence (RFC 8785 §3.2.3).
pub fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Write a string formatted according to RFC 8785 §3.2.2.2 minimal escaping.
pub fn write_jcs_string(s: &str, out: &mut impl fmt::Write) -> fmt::Result {
    out.write_char('"')?;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        let esc = match ch {
            '"' => Some("\\\""),
            '\\' => Some("\\\\"),
            '\x08' => Some("\\b"),
            '\t' => Some("\\t"),
            '\n' => Some("\\n"),
            '\x0C' => Some("\\f"),
            '\r' => Some("\\r"),
            c if u32::from(c) < 0x20 => {
                if let Some(prefix) = s.get(start..idx)
                    && !prefix.is_empty()
                {
                    out.write_str(prefix)?;
                }
                write!(out, "\\u{:04x}", u32::from(c))?;
                start = idx + ch.len_utf8();
                continue;
            }
            _ => None,
        };
        if let Some(seq) = esc {
            if let Some(prefix) = s.get(start..idx)
                && !prefix.is_empty()
            {
                out.write_str(prefix)?;
            }
            out.write_str(seq)?;
            start = idx + ch.len_utf8();
        }
    }
    if let Some(tail) = s.get(start..)
        && !tail.is_empty()
    {
        out.write_str(tail)?;
    }
    out.write_char('"')
}

/// Pre-normalization resource bounds enforced while parsing a policy document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseLimits {
    pub max_input_bytes: usize,
    pub max_depth: usize,
    pub max_json_members: usize,
    pub max_array_elements: usize,
}

impl ParseLimits {
    pub const fn new(
        max_input_bytes: usize,
        max_depth: usize,
        max_json_members: usize,
        max_array_elements: usize,
    ) -> Self {
        Self {
            max_input_bytes,
            max_depth,
            max_json_members,
            max_array_elements,
        }
    }
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 64 * 1024,
            max_depth: 16,
            max_json_members: 256,
            max_array_elements: 1024,
        }
    }
}

/// Errors produced when parsing, validating, or resolving a schema-1 policy document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum PolicyDocumentError {
    ConstructionLimitExceeded,
    InvalidJson,
    InvalidString,
    DuplicateKey,
    InvalidInteger,
    IntegerOutOfRange,
    WrongType,
    UnknownMember,
    MissingMember,
    UnsupportedSchema,
    UnsupportedSemantics,
    InvalidId,
    InvalidDigest,
    UnsupportedEdition,
    EditionDigestMismatch,
    UnknownId,
    MissingRepertoire,
    EmptyPacks,
    ConflictingRepertoire,
    IncompatiblePolicy,
    ConflictingLimits,
    DuplicateRule,
    NoRepair,
    InvalidValue,
    InvalidStages,
    UnsupportedExtension,
    FieldRuleMismatch,
    AllocationFailed,
    FeatureDisabled {
        feature: &'static str,
        id: &'static str,
    },
}

impl PolicyDocumentError {
    /// If this error is [`PolicyDocumentError::FeatureDisabled`], return `(feature, id)`.
    pub const fn disabled_feature(&self) -> Option<(&'static str, &'static str)> {
        match *self {
            Self::FeatureDisabled { feature, id } => Some((feature, id)),
            _ => None,
        }
    }
}

impl fmt::Display for PolicyDocumentError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::FeatureDisabled { feature, id } = *self {
            return write!(
                out,
                "{id} requires the `{feature}` crate feature, which is disabled in this build"
            );
        }
        out.write_str(match self {
            Self::ConstructionLimitExceeded => "policy document exceeds construction limits",
            Self::InvalidJson => "invalid UTF-8 or JSON syntax",
            Self::InvalidString => "invalid UTF-16 surrogate escape in JSON string",
            Self::DuplicateKey => "duplicate JSON object key",
            Self::InvalidInteger => "JSON number must be a non-negative decimal integer",
            Self::IntegerOutOfRange => "integer exceeds 0..=9007199254740991",
            Self::WrongType => "unexpected JSON value type",
            Self::UnknownMember => "unknown policy document member",
            Self::MissingMember => "missing required policy document member",
            Self::UnsupportedSchema => "unsupported policy schema version",
            Self::UnsupportedSemantics => "unsupported policy semantics version",
            Self::InvalidId => "invalid policy identifier syntax",
            Self::InvalidDigest => "invalid SHA-256 hex digest syntax",
            Self::UnsupportedEdition => "edition is not supported by this build",
            Self::EditionDigestMismatch => "edition digest does not match installed edition",
            Self::UnknownId => "unknown rule, pack or field identifier",
            Self::MissingRepertoire => "missing repertoire selection",
            Self::EmptyPacks => "repertoire packs array must not be empty",
            Self::ConflictingRepertoire => "packs member is not allowed in unrestricted mode",
            Self::IncompatiblePolicy => {
                "policy parameters are incompatible with the asserted field"
            }
            Self::ConflictingLimits => "minimum limit exceeds maximum limit",
            Self::DuplicateRule => "duplicate rule ID in rules array",
            Self::NoRepair => "rule has no schema-1 repair definition",
            Self::InvalidValue => "invalid enumerated member value",
            Self::InvalidStages => "invalid or mismatched rule stages",
            Self::UnsupportedExtension => "non-empty extension arrays are unsupported in 1.0",
            Self::FieldRuleMismatch => "expanded rules do not match the asserted field definition",
            Self::AllocationFailed => "memory allocation failed",
            Self::FeatureDisabled { .. } => "required crate feature is disabled in this build",
        })
    }
}

impl std::error::Error for PolicyDocumentError {}

fn try_vec_with_capacity<T>(cap: usize) -> Result<Vec<T>, PolicyDocumentError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(cap)
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    Ok(vec)
}

fn try_push_vec<T>(vec: &mut Vec<T>, item: T) -> Result<(), PolicyDocumentError> {
    if vec.len() == vec.capacity() {
        let extra = vec.len().max(4);
        if vec.try_reserve_exact(extra).is_err() {
            vec.try_reserve_exact(1)
                .map_err(|_| PolicyDocumentError::AllocationFailed)?;
        }
    }
    vec.push(item);
    Ok(())
}

pub(crate) fn try_vec_from_slice<T: Copy>(slice: &[T]) -> Result<Vec<T>, BuildError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(slice.len())
        .map_err(|_| BuildError::AllocationFailed)?;
    vec.extend_from_slice(slice);
    Ok(vec)
}

fn try_push_str(out: &mut String, s: &str) -> Result<(), PolicyDocumentError> {
    out.try_reserve(s.len())
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    out.push_str(s);
    Ok(())
}

fn try_push_char(out: &mut String, ch: char) -> Result<(), PolicyDocumentError> {
    out.try_reserve(ch.len_utf8())
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    out.push(ch);
    Ok(())
}

fn try_clone_str(s: &str) -> Result<String, PolicyDocumentError> {
    let mut out = String::new();
    try_push_str(&mut out, s)?;
    Ok(out)
}

struct FallibleJsonString(String);

impl fmt::Write for FallibleJsonString {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.try_reserve(s.len()).map_err(|_| fmt::Error)?;
        self.0.push_str(s);
        Ok(())
    }
}

pub(crate) fn try_resolved_policy_canonical_json(
    policy: &ResolvedPolicy,
) -> Result<String, PolicyDocumentError> {
    let mut out = FallibleJsonString(String::new());
    write_resolved_policy_canonical(policy, &mut out)
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    Ok(out.0)
}

/// JSON object whose decoded keys are unique and sorted in RFC 8785 UTF-16 code unit order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct JcsObject {
    entries: Vec<(String, JcsValue)>,
}

impl JcsObject {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[(String, JcsValue)] {
        &self.entries
    }

    pub fn iter(&self) -> std::slice::Iter<'_, (String, JcsValue)> {
        self.entries.iter()
    }

    pub fn get(&self, key: &str) -> Option<&JcsValue> {
        self.entries
            .binary_search_by(|(k, _)| cmp_utf16(k, key))
            .ok()
            .and_then(|idx| self.entries.get(idx))
            .map(|(_, v)| v)
    }

    pub fn insert_unique(
        &mut self,
        key: String,
        value: JcsValue,
    ) -> Result<(), PolicyDocumentError> {
        match self.entries.binary_search_by(|(k, _)| cmp_utf16(k, &key)) {
            Ok(_) => Err(PolicyDocumentError::DuplicateKey),
            Err(pos) => {
                if self.entries.len() == self.entries.capacity() {
                    let extra = self.entries.len().max(4);
                    if self.entries.try_reserve_exact(extra).is_err() {
                        self.entries
                            .try_reserve_exact(1)
                            .map_err(|_| PolicyDocumentError::AllocationFailed)?;
                    }
                }
                self.entries.insert(pos, (key, value));
                Ok(())
            }
        }
    }
}

/// Validated integer representable in schema-1 canonical JSON (`0..=MAX_POLICY_INT`).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct JcsInt(u64);

impl JcsInt {
    /// Construct a validated schema-1 integer when `value <= MAX_POLICY_INT`.
    pub const fn new(value: u64) -> Option<Self> {
        if value <= MAX_POLICY_INT {
            Some(Self(value))
        } else {
            None
        }
    }

    /// Return the underlying integer value (`<= MAX_POLICY_INT`).
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for JcsInt {
    type Error = PolicyDocumentError;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or(PolicyDocumentError::IntegerOutOfRange)
    }
}

impl From<JcsInt> for u64 {
    fn from(value: JcsInt) -> Self {
        value.0
    }
}

impl fmt::Display for JcsInt {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}", self.0)
    }
}

/// Restricted JSON AST supporting schema-1 canonical types (integers in `0..=MAX_POLICY_INT`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum JcsValue {
    Null,
    Bool(bool),
    Integer(JcsInt),
    String(String),
    Array(Vec<JcsValue>),
    Object(JcsObject),
}

impl JcsValue {
    /// Construct a validated [`JcsValue::Integer`] when `value <= MAX_POLICY_INT`.
    pub const fn integer(value: u64) -> Result<Self, PolicyDocumentError> {
        match JcsInt::new(value) {
            Some(int) => Ok(Self::Integer(int)),
            None => Err(PolicyDocumentError::IntegerOutOfRange),
        }
    }
    /// Parse strict UTF-8 JSON bytes using default [`ParseLimits`].
    pub fn parse(bytes: &[u8]) -> Result<Self, PolicyDocumentError> {
        Self::parse_with_limits(bytes, ParseLimits::default())
    }

    /// Parse a UTF-8 JSON string using default [`ParseLimits`].
    pub fn parse_str(json: &str) -> Result<Self, PolicyDocumentError> {
        Self::parse(json.as_bytes())
    }

    /// Parse strict UTF-8 JSON bytes enforcing `limits` before set normalization.
    pub fn parse_with_limits(
        bytes: &[u8],
        limits: ParseLimits,
    ) -> Result<Self, PolicyDocumentError> {
        if bytes.len() > limits.max_input_bytes {
            return Err(PolicyDocumentError::ConstructionLimitExceeded);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| PolicyDocumentError::InvalidJson)?;
        if text.starts_with('\u{FEFF}') {
            return Err(PolicyDocumentError::InvalidJson);
        }
        let mut parser = JsonParser {
            src: text.as_bytes(),
            pos: 0,
            limits,
            members_seen: 0,
            array_elements_seen: 0,
        };
        parser.skip_ws();
        let val = parser.parse_value(0)?;
        parser.skip_ws();
        if parser.pos != parser.src.len() {
            return Err(PolicyDocumentError::InvalidJson);
        }
        Ok(val)
    }

    /// Write RFC 8785 canonical JSON to `out`.
    pub fn write_canonical(&self, out: &mut impl fmt::Write) -> fmt::Result {
        match self {
            Self::Null => out.write_str("null"),
            Self::Bool(true) => out.write_str("true"),
            Self::Bool(false) => out.write_str("false"),
            Self::Integer(n) => write!(out, "{n}"),
            Self::String(s) => write_jcs_string(s, out),
            Self::Array(items) => {
                out.write_char('[')?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.write_char(',')?;
                    }
                    item.write_canonical(out)?;
                }
                out.write_char(']')
            }
            Self::Object(obj) => {
                out.write_char('{')?;
                for (i, (k, v)) in obj.entries().iter().enumerate() {
                    if i > 0 {
                        out.write_char(',')?;
                    }
                    write_jcs_string(k, out)?;
                    out.write_char(':')?;
                    v.write_canonical(out)?;
                }
                out.write_char('}')
            }
        }
    }

    /// Serialize to an RFC 8785 canonical JSON string.
    pub fn to_canonical_string(&self) -> String {
        let mut out = String::new();
        let _ = self.write_canonical(&mut out);
        out
    }

    pub const fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Integer(n) => Some(n.value()),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JcsValue]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub const fn as_object(&self) -> Option<&JcsObject> {
        match self {
            Self::Object(obj) => Some(obj),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    src: &'a [u8],
    pos: usize,
    limits: ParseLimits,
    members_seen: usize,
    array_elements_seen: usize,
}

impl JsonParser<'_> {
    #[inline]
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    #[inline]
    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.pos
            .checked_add(offset)
            .and_then(|idx| self.src.get(idx).copied())
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), PolicyDocumentError> {
        for &expected in lit {
            match self.peek() {
                Some(b) if b == expected => self.pos += 1,
                _ => return Err(PolicyDocumentError::InvalidJson),
            }
        }
        Ok(())
    }

    fn parse_value(&mut self, depth: usize) -> Result<JcsValue, PolicyDocumentError> {
        let Some(b) = self.peek() else {
            return Err(PolicyDocumentError::InvalidJson);
        };
        match b {
            b'n' => {
                self.expect_literal(b"null")?;
                Ok(JcsValue::Null)
            }
            b't' => {
                self.expect_literal(b"true")?;
                Ok(JcsValue::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Ok(JcsValue::Bool(false))
            }
            b'"' => self.parse_string().map(JcsValue::String),
            b'[' => {
                if depth >= self.limits.max_depth {
                    return Err(PolicyDocumentError::ConstructionLimitExceeded);
                }
                self.parse_array(depth + 1)
            }
            b'{' => {
                if depth >= self.limits.max_depth {
                    return Err(PolicyDocumentError::ConstructionLimitExceeded);
                }
                self.parse_object(depth + 1)
            }
            b'-' => self.parse_negative_number(),
            b'0'..=b'9' => self.parse_integer().map(JcsValue::Integer),
            _ => Err(PolicyDocumentError::InvalidJson),
        }
    }

    fn consume_frac_and_exp(&mut self) -> Result<bool, PolicyDocumentError> {
        let mut saw_non_int = false;
        if self.peek() == Some(b'.') {
            saw_non_int = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(PolicyDocumentError::InvalidJson);
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            saw_non_int = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(PolicyDocumentError::InvalidJson);
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(saw_non_int)
    }

    fn parse_negative_number(&mut self) -> Result<JcsValue, PolicyDocumentError> {
        self.pos += 1; // '-'
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(PolicyDocumentError::InvalidJson);
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(PolicyDocumentError::InvalidJson),
        }
        let _ = self.consume_frac_and_exp()?;
        Err(PolicyDocumentError::InvalidInteger)
    }

    fn parse_integer(&mut self) -> Result<JcsInt, PolicyDocumentError> {
        let Some(first) = self.peek() else {
            return Err(PolicyDocumentError::InvalidJson);
        };
        if first == b'0' {
            self.pos += 1;
            if matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(PolicyDocumentError::InvalidJson);
            }
            if self.consume_frac_and_exp()? {
                return Err(PolicyDocumentError::InvalidInteger);
            }
            return JcsInt::try_from(0);
        }

        let mut value = 0u64;
        let mut out_of_range = false;
        while let Some(b) = self.peek() {
            if !b.is_ascii_digit() {
                break;
            }
            if !out_of_range {
                match value
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(u64::from(b - b'0')))
                {
                    Some(v) if v <= MAX_POLICY_INT => value = v,
                    _ => out_of_range = true,
                }
            }
            self.pos += 1;
        }

        if self.consume_frac_and_exp()? {
            return Err(PolicyDocumentError::InvalidInteger);
        }
        if out_of_range {
            return Err(PolicyDocumentError::IntegerOutOfRange);
        }
        JcsInt::try_from(value)
    }

    fn parse_hex4(&mut self) -> Result<u16, PolicyDocumentError> {
        let mut acc = 0u16;
        for _ in 0..4 {
            let Some(b) = self.peek() else {
                return Err(PolicyDocumentError::InvalidJson);
            };
            let nib = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(PolicyDocumentError::InvalidJson),
            };
            acc = (acc << 4) | u16::from(nib);
            self.pos += 1;
        }
        Ok(acc)
    }

    fn parse_string(&mut self) -> Result<String, PolicyDocumentError> {
        if self.peek() != Some(b'"') {
            return Err(PolicyDocumentError::InvalidJson);
        }
        self.pos += 1;

        let mut out = String::new();
        let mut chunk_start = self.pos;

        while let Some(b) = self.peek() {
            if b == b'"' {
                if let Some(bytes) = self.src.get(chunk_start..self.pos)
                    && !bytes.is_empty()
                {
                    let s =
                        std::str::from_utf8(bytes).map_err(|_| PolicyDocumentError::InvalidJson)?;
                    try_push_str(&mut out, s)?;
                }
                self.pos += 1;
                return Ok(out);
            }
            if b < 0x20 {
                return Err(PolicyDocumentError::InvalidJson);
            }
            if b == b'\\' {
                if let Some(bytes) = self.src.get(chunk_start..self.pos)
                    && !bytes.is_empty()
                {
                    let s =
                        std::str::from_utf8(bytes).map_err(|_| PolicyDocumentError::InvalidJson)?;
                    try_push_str(&mut out, s)?;
                }
                self.pos += 1;
                let Some(esc) = self.peek() else {
                    return Err(PolicyDocumentError::InvalidJson);
                };
                self.pos += 1;
                match esc {
                    b'"' => try_push_char(&mut out, '"')?,
                    b'\\' => try_push_char(&mut out, '\\')?,
                    b'/' => try_push_char(&mut out, '/')?,
                    b'b' => try_push_char(&mut out, '\x08')?,
                    b'f' => try_push_char(&mut out, '\x0C')?,
                    b'n' => try_push_char(&mut out, '\n')?,
                    b'r' => try_push_char(&mut out, '\r')?,
                    b't' => try_push_char(&mut out, '\t')?,
                    b'u' => {
                        let u1 = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&u1) {
                            if self.peek() != Some(b'\\') || self.peek_at(1) != Some(b'u') {
                                return Err(PolicyDocumentError::InvalidString);
                            }
                            self.pos += 2;
                            let u2 = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&u2) {
                                return Err(PolicyDocumentError::InvalidString);
                            }
                            let cp = 0x10000
                                + (((u32::from(u1) - 0xD800) << 10) | (u32::from(u2) - 0xDC00));
                            let ch =
                                char::from_u32(cp).ok_or(PolicyDocumentError::InvalidString)?;
                            try_push_char(&mut out, ch)?;
                        } else if (0xDC00..=0xDFFF).contains(&u1) {
                            return Err(PolicyDocumentError::InvalidString);
                        } else {
                            let ch = char::from_u32(u32::from(u1))
                                .ok_or(PolicyDocumentError::InvalidString)?;
                            try_push_char(&mut out, ch)?;
                        }
                    }
                    _ => return Err(PolicyDocumentError::InvalidJson),
                }
                chunk_start = self.pos;
                continue;
            }
            self.pos += 1;
        }

        Err(PolicyDocumentError::InvalidJson)
    }

    fn parse_array(&mut self, depth: usize) -> Result<JcsValue, PolicyDocumentError> {
        self.pos += 1; // '['
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JcsValue::Array(items));
        }

        loop {
            self.skip_ws();
            self.array_elements_seen = self.array_elements_seen.saturating_add(1);
            if self.array_elements_seen > self.limits.max_array_elements {
                return Err(PolicyDocumentError::ConstructionLimitExceeded);
            }
            let item = self.parse_value(depth)?;
            try_push_vec(&mut items, item)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JcsValue::Array(items));
                }
                _ => return Err(PolicyDocumentError::InvalidJson),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JcsValue, PolicyDocumentError> {
        self.pos += 1; // '{'
        self.skip_ws();
        let mut obj = JcsObject::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JcsValue::Object(obj));
        }

        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(PolicyDocumentError::InvalidJson);
            }
            self.members_seen = self.members_seen.saturating_add(1);
            if self.members_seen > self.limits.max_json_members {
                return Err(PolicyDocumentError::ConstructionLimitExceeded);
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(PolicyDocumentError::InvalidJson);
            }
            self.pos += 1;
            self.skip_ws();
            let val = self.parse_value(depth)?;
            obj.insert_unique(key, val)?;

            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JcsValue::Object(obj));
                }
                _ => return Err(PolicyDocumentError::InvalidJson),
            }
        }
    }
}

// ============================================================================
// ABNF Identifier Validation
// ============================================================================

pub(crate) fn is_abnf_uint(s: &str) -> bool {
    s == "0" || is_abnf_positive(s)
}

pub(crate) fn is_abnf_positive(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    matches!(first, b'1'..=b'9') && bytes.all(|b| b.is_ascii_digit())
}

fn is_abnf_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    let mut prev_hyphen = false;
    for b in bytes {
        match b {
            b'a'..=b'z' | b'0'..=b'9' => prev_hyphen = false,
            b'-' => {
                if prev_hyphen {
                    return false;
                }
                prev_hyphen = true;
            }
            _ => return false,
        }
    }
    !prev_hyphen
}

pub(crate) fn is_abnf_definition_id(s: &str) -> bool {
    let Some((name, rev)) = s.split_once('@') else {
        return false;
    };
    is_abnf_name(name) && is_abnf_positive(rev)
}

fn is_abnf_semantics_id(s: &str) -> bool {
    let Some(rev) = s.strip_prefix("core@") else {
        return false;
    };
    is_abnf_positive(rev)
}

fn is_abnf_version_tuple(s: &str, min_parts: usize, max_parts: usize) -> bool {
    let mut count = 0usize;
    for part in s.split('.') {
        count += 1;
        if count > max_parts || !is_abnf_uint(part) {
            return false;
        }
    }
    count >= min_parts
}

pub(crate) fn is_abnf_edition_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('u') else {
        return false;
    };
    let Some((unicode_ver, rest)) = rest.split_once("-e") else {
        return false;
    };
    let Some((emoji_ver, rest)) = rest.split_once("-cldr") else {
        return false;
    };
    let Some((cldr_ver, rev)) = rest.split_once("-r") else {
        return false;
    };
    is_abnf_version_tuple(unicode_ver, 3, 3)
        && is_abnf_version_tuple(emoji_ver, 2, 2)
        && is_abnf_version_tuple(cldr_ver, 1, 3)
        && is_abnf_positive(rev)
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// ============================================================================
// Schema-1 PolicySpec & Resolution
// ============================================================================

#[derive(Clone, Debug, Eq, PartialEq)]
enum SpecRepertoire {
    Unrestricted,
    Packs(Vec<String>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SpecRule {
    id: String,
    action: RuleAction,
}

/// Validated, pre-resolution schema-1 policy document (compact request or expanded document).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicySpec {
    edition: String,
    edition_digest: Option<String>,
    field: Option<String>,
    ingress: IngressConfig,
    repertoire: SpecRepertoire,
    rules: Option<Vec<SpecRule>>,
    limits: Limits,
}

impl PolicySpec {
    /// Parse and validate a schema-1 JSON policy document using default [`ParseLimits`].
    pub fn parse(bytes: &[u8]) -> Result<Self, PolicyDocumentError> {
        Self::parse_with_limits(bytes, ParseLimits::default())
    }

    /// Parse and validate a schema-1 UTF-8 JSON policy document using default [`ParseLimits`].
    pub fn parse_str(json: &str) -> Result<Self, PolicyDocumentError> {
        Self::parse(json.as_bytes())
    }

    /// Parse and validate a schema-1 JSON policy document enforcing `limits` before normalization.
    pub fn parse_with_limits(
        bytes: &[u8],
        limits: ParseLimits,
    ) -> Result<Self, PolicyDocumentError> {
        let root = JcsValue::parse_with_limits(bytes, limits)?;
        Self::from_jcs_value(&root)
    }

    /// Whether this document was parsed from the compact request form (no `rules` member).
    pub const fn is_compact(&self) -> bool {
        self.rules.is_none()
    }

    pub fn edition(&self) -> &str {
        &self.edition
    }

    pub fn edition_digest(&self) -> Option<&str> {
        self.edition_digest.as_deref()
    }

    pub fn field(&self) -> Option<&str> {
        self.field.as_deref()
    }

    pub const fn ingress(&self) -> IngressConfig {
        self.ingress
    }

    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    fn from_jcs_value(value: &JcsValue) -> Result<Self, PolicyDocumentError> {
        let Some(root) = value.as_object() else {
            return Err(PolicyDocumentError::WrongType);
        };

        for (key, _) in root.entries() {
            match key.as_str() {
                "schema" | "semantics" | "edition" | "edition_digest" | "field" | "ingress"
                | "repertoire" | "rules" | "limits" | "patterns" => {}
                _ => return Err(PolicyDocumentError::UnknownMember),
            }
        }

        let is_expanded = root.get("rules").is_some();

        match root.get("schema") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::Integer(n)) if n.value() == 1 => {}
            Some(JcsValue::Integer(_)) => return Err(PolicyDocumentError::UnsupportedSchema),
            Some(_) => return Err(PolicyDocumentError::WrongType),
        }

        match root.get("semantics") {
            None => {
                if is_expanded {
                    return Err(PolicyDocumentError::MissingMember);
                }
            }
            Some(JcsValue::String(s)) => {
                if !is_abnf_semantics_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                if s != "core@1" {
                    return Err(PolicyDocumentError::UnsupportedSemantics);
                }
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        }

        let edition = match root.get("edition") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::String(s)) => {
                if !is_abnf_edition_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                try_clone_str(s)?
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let edition_digest = match root.get("edition_digest") {
            None => {
                if is_expanded {
                    return Err(PolicyDocumentError::MissingMember);
                }
                None
            }
            Some(JcsValue::String(s)) => {
                if !is_sha256_hex(s) {
                    return Err(PolicyDocumentError::InvalidDigest);
                }
                Some(try_clone_str(s)?)
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let field = match root.get("field") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::Null) => {
                if is_expanded {
                    None
                } else {
                    return Err(PolicyDocumentError::WrongType);
                }
            }
            Some(JcsValue::String(s)) => {
                if !is_abnf_definition_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                Some(try_clone_str(s)?)
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let ingress = match root.get("ingress") {
            None => {
                if is_expanded {
                    return Err(PolicyDocumentError::MissingMember);
                }
                IngressConfig::strict_text()
            }
            Some(val) => parse_ingress(val, is_expanded)?,
        };

        let repertoire = match root.get("repertoire") {
            None => return Err(PolicyDocumentError::MissingRepertoire),
            Some(val) => parse_repertoire(val)?,
        };

        let rules = match root.get("rules") {
            None => None,
            Some(val) => Some(parse_rules(val)?),
        };

        let limits = match root.get("limits") {
            None => Limits::empty(),
            Some(val) => parse_limits(val)?,
        };

        if let Some(patterns_val) = root.get("patterns") {
            let Some(items) = patterns_val.as_array() else {
                return Err(PolicyDocumentError::WrongType);
            };
            if !items.is_empty() {
                return Err(PolicyDocumentError::UnsupportedExtension);
            }
        }

        Ok(Self {
            edition,
            edition_digest,
            field,
            ingress,
            repertoire,
            rules,
            limits,
        })
    }

    /// Resolve this validated policy document against the installed edition and catalogue.
    pub fn resolve(&self) -> Result<ResolvedPolicy, PolicyDocumentError> {
        let edition = match resolve_installed_edition(&self.edition) {
            Some(edition) => edition,
            None => {
                if !cfg!(feature = "edition-u18")
                    && crate::str_eq(&self.edition, generated_properties::EDITION_ID)
                {
                    return Err(PolicyDocumentError::FeatureDisabled {
                        feature: "edition-u18",
                        id: generated_properties::EDITION_ID,
                    });
                }
                return Err(PolicyDocumentError::UnsupportedEdition);
            }
        };

        if let Some(supplied) = &self.edition_digest
            && supplied != edition.digest()
        {
            return Err(PolicyDocumentError::EditionDigestMismatch);
        }

        let field = match &self.field {
            Some(id) => Some(FieldId::from_id(id).ok_or(PolicyDocumentError::UnknownId)?),
            None => None,
        };

        let repertoire = match &self.repertoire {
            SpecRepertoire::Unrestricted => Repertoire::unrestricted(),
            SpecRepertoire::Packs(pack_ids) => {
                let mut resolved = try_vec_with_capacity(pack_ids.len())?;
                for id in pack_ids {
                    let pack_id = PackId::from_id(id).ok_or(PolicyDocumentError::UnknownId)?;
                    if let Err(BuildError::FeatureDisabled { feature, id }) =
                        check_pack_feature(pack_id)
                    {
                        return Err(PolicyDocumentError::FeatureDisabled { feature, id });
                    }
                    resolved.push(pack_id);
                }
                let pack_set = PackSet::new(resolved).map_err(|err| match err {
                    BuildError::EmptyPacks => PolicyDocumentError::EmptyPacks,
                    _ => PolicyDocumentError::InvalidValue,
                })?;
                Repertoire::packs(pack_set)
            }
        };

        match &self.rules {
            None => {
                let field_id = field.ok_or(PolicyDocumentError::MissingMember)?;
                ResolvedPolicy::field(edition, field_id, repertoire, self.limits, self.ingress)
                    .map_err(|err| match err {
                        BuildError::ConflictingLimits(_) => PolicyDocumentError::ConflictingLimits,
                        BuildError::LimitOutOfRange(_) => PolicyDocumentError::IntegerOutOfRange,
                        BuildError::IncompatiblePolicy => PolicyDocumentError::IncompatiblePolicy,
                        BuildError::AllocationFailed => PolicyDocumentError::AllocationFailed,
                        BuildError::FeatureDisabled { feature, id } => {
                            PolicyDocumentError::FeatureDisabled { feature, id }
                        }
                        _ => PolicyDocumentError::InvalidValue,
                    })
            }
            Some(rule_specs) => {
                self.limits.validate().map_err(|err| match err {
                    BuildError::LimitOutOfRange(_) => PolicyDocumentError::IntegerOutOfRange,
                    _ => PolicyDocumentError::ConflictingLimits,
                })?;

                let mut resolved_rules = try_vec_with_capacity(rule_specs.len())?;
                for entry in rule_specs {
                    let rule_id =
                        RuleId::from_id(&entry.id).ok_or(PolicyDocumentError::UnknownId)?;
                    if entry.action == RuleAction::Repair && !rule_id.descriptor().is_repairable() {
                        return Err(PolicyDocumentError::NoRepair);
                    }
                    if let Err(BuildError::FeatureDisabled { feature, id }) =
                        check_rule_feature_for_edition(edition, rule_id)
                    {
                        return Err(PolicyDocumentError::FeatureDisabled { feature, id });
                    }
                    resolved_rules.push(RuleEntry::new(rule_id, entry.action));
                }
                resolved_rules.sort_unstable_by_key(|a| a.id);

                if let Some(field_id) = field {
                    if resolved_rules.as_slice() != ResolvedPolicy::field_definition_rules(field_id)
                    {
                        return Err(PolicyDocumentError::FieldRuleMismatch);
                    }
                    if !field_accepts_parameters(field_id, &repertoire, &self.limits, &self.ingress)
                    {
                        return Err(PolicyDocumentError::IncompatiblePolicy);
                    }
                }

                Ok(ResolvedPolicy::from_parts(
                    edition,
                    field,
                    self.ingress,
                    repertoire,
                    resolved_rules,
                    self.limits,
                ))
            }
        }
    }
}

fn parse_ingress(value: &JcsValue, expanded: bool) -> Result<IngressConfig, PolicyDocumentError> {
    let Some(obj) = value.as_object() else {
        return Err(PolicyDocumentError::WrongType);
    };
    for (key, _) in obj.entries() {
        match key.as_str() {
            "mode" | "bom" => {}
            _ => return Err(PolicyDocumentError::UnknownMember),
        }
    }

    let mode = match obj.get("mode") {
        None => {
            if expanded {
                return Err(PolicyDocumentError::MissingMember);
            }
            IngressMode::Strict
        }
        Some(JcsValue::String(s)) => s
            .parse::<IngressMode>()
            .map_err(|_| PolicyDocumentError::InvalidValue)?,
        Some(_) => return Err(PolicyDocumentError::WrongType),
    };

    let bom = match obj.get("bom") {
        None => {
            if expanded {
                return Err(PolicyDocumentError::MissingMember);
            }
            BomMode::Text
        }
        Some(JcsValue::String(s)) => s
            .parse::<BomMode>()
            .map_err(|_| PolicyDocumentError::InvalidValue)?,
        Some(_) => return Err(PolicyDocumentError::WrongType),
    };

    Ok(IngressConfig::new(mode, bom))
}

fn parse_empty_extension_array(obj: &JcsObject, field: &str) -> Result<(), PolicyDocumentError> {
    if let Some(val) = obj.get(field) {
        let Some(items) = val.as_array() else {
            return Err(PolicyDocumentError::WrongType);
        };
        if !items.is_empty() {
            return Err(PolicyDocumentError::UnsupportedExtension);
        }
    }
    Ok(())
}

fn parse_repertoire(value: &JcsValue) -> Result<SpecRepertoire, PolicyDocumentError> {
    let Some(obj) = value.as_object() else {
        return Err(PolicyDocumentError::WrongType);
    };
    for (key, _) in obj.entries() {
        match key.as_str() {
            "mode" | "packs" | "additions" | "exclusions" => {}
            _ => return Err(PolicyDocumentError::UnknownMember),
        }
    }

    let mode = match obj.get("mode") {
        None => return Err(PolicyDocumentError::MissingMember),
        Some(JcsValue::String(s)) => match s.as_str() {
            "packs" => true,
            "unrestricted" => false,
            _ => return Err(PolicyDocumentError::InvalidValue),
        },
        Some(_) => return Err(PolicyDocumentError::WrongType),
    };

    parse_empty_extension_array(obj, "additions")?;
    parse_empty_extension_array(obj, "exclusions")?;

    if !mode {
        if obj.get("packs").is_some() {
            return Err(PolicyDocumentError::ConflictingRepertoire);
        }
        return Ok(SpecRepertoire::Unrestricted);
    }

    let Some(packs_val) = obj.get("packs") else {
        return Err(PolicyDocumentError::MissingMember);
    };
    let Some(items) = packs_val.as_array() else {
        return Err(PolicyDocumentError::WrongType);
    };
    if items.is_empty() {
        return Err(PolicyDocumentError::EmptyPacks);
    }

    let mut packs = try_vec_with_capacity(items.len())?;
    for item in items {
        let Some(s) = item.as_str() else {
            return Err(PolicyDocumentError::WrongType);
        };
        if !is_abnf_definition_id(s) {
            return Err(PolicyDocumentError::InvalidId);
        }
        packs.push(try_clone_str(s)?);
    }
    packs.sort_unstable();
    packs.dedup();
    Ok(SpecRepertoire::Packs(packs))
}

fn parse_rules(value: &JcsValue) -> Result<Vec<SpecRule>, PolicyDocumentError> {
    let Some(items) = value.as_array() else {
        return Err(PolicyDocumentError::WrongType);
    };
    let mut rules: Vec<SpecRule> = try_vec_with_capacity(items.len())?;

    for item in items {
        let Some(obj) = item.as_object() else {
            return Err(PolicyDocumentError::WrongType);
        };
        for (key, _) in obj.entries() {
            match key.as_str() {
                "id" | "action" | "stages" | "exceptions" => {}
                _ => return Err(PolicyDocumentError::UnknownMember),
            }
        }

        let id = match obj.get("id") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::String(s)) => {
                if !is_abnf_definition_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                try_clone_str(s)?
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let action = match obj.get("action") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::String(s)) => s
                .parse::<RuleAction>()
                .map_err(|_| PolicyDocumentError::InvalidValue)?,
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let Some(stages_val) = obj.get("stages") else {
            return Err(PolicyDocumentError::MissingMember);
        };
        let Some(stage_items) = stages_val.as_array() else {
            return Err(PolicyDocumentError::WrongType);
        };
        let mut stage_set = [false; 4];
        for stage_item in stage_items {
            let Some(stage_str) = stage_item.as_str() else {
                return Err(PolicyDocumentError::WrongType);
            };
            let stage = stage_str
                .parse::<Stage>()
                .map_err(|_| PolicyDocumentError::InvalidStages)?;
            let slot = match stage {
                Stage::CandidateRejection => 0,
                Stage::OutputRejection => 1,
                Stage::RepairInput => 2,
                Stage::OutputPostcondition => 3,
            };
            if let Some(flag) = stage_set.get_mut(slot) {
                *flag = true;
            }
        }
        let expected_stage_set = match action {
            RuleAction::Reject => [true, true, false, false],
            RuleAction::Repair => [false, false, true, true],
        };
        if stage_set != expected_stage_set {
            return Err(PolicyDocumentError::InvalidStages);
        }

        parse_empty_extension_array(obj, "exceptions")?;

        if rules.iter().any(|existing| existing.id == id) {
            return Err(PolicyDocumentError::DuplicateRule);
        }
        rules.push(SpecRule { id, action });
    }

    rules.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Ok(rules)
}

fn parse_limits(value: &JcsValue) -> Result<Limits, PolicyDocumentError> {
    let Some(obj) = value.as_object() else {
        return Err(PolicyDocumentError::WrongType);
    };
    let mut limits = Limits::empty();
    for (unit_key, unit_val) in obj.entries() {
        let unit = unit_key
            .parse::<Unit>()
            .map_err(|_| PolicyDocumentError::UnknownMember)?;
        let Some(unit_obj) = unit_val.as_object() else {
            return Err(PolicyDocumentError::WrongType);
        };
        for (bound_key, _) in unit_obj.entries() {
            match bound_key.as_str() {
                "min" | "max" => {}
                _ => return Err(PolicyDocumentError::UnknownMember),
            }
        }
        let min = match unit_obj.get("min") {
            None => None,
            Some(JcsValue::Integer(n)) => Some(n.value()),
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };
        let max = match unit_obj.get("max") {
            None => None,
            Some(JcsValue::Integer(n)) => Some(n.value()),
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };
        let bounds = LimitBounds { min, max };
        bounds.validate(unit).map_err(|err| match err {
            BuildError::LimitOutOfRange(_) => PolicyDocumentError::IntegerOutOfRange,
            _ => PolicyDocumentError::ConflictingLimits,
        })?;
        *limits.get_mut(unit) = bounds;
    }
    Ok(limits)
}

pub(crate) fn resolve_installed_edition(id: &str) -> Option<Edition> {
    let edition = Edition::from_id(id)?;
    if crate::str_eq(edition.id(), generated_properties::EDITION_ID)
        && crate::str_eq(edition.digest(), generated_properties::EDITION_DIGEST)
    {
        Some(edition)
    } else {
        None
    }
}

pub(crate) fn write_resolved_policy_canonical(
    policy: &ResolvedPolicy,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    out.write_str("{\"edition\":")?;
    write_jcs_string(policy.edition().id(), out)?;
    out.write_str(",\"edition_digest\":")?;
    write_jcs_string(policy.edition().digest(), out)?;
    out.write_str(",\"field\":")?;
    match policy.field_id() {
        Some(field) => write_jcs_string(field.as_str(), out)?,
        None => out.write_str("null")?,
    }
    out.write_str(",\"ingress\":{\"bom\":")?;
    write_jcs_string(policy.ingress().bom.as_str(), out)?;
    out.write_str(",\"mode\":")?;
    write_jcs_string(policy.ingress().mode.as_str(), out)?;
    out.write_char('}')?;

    let limits = policy.limits();
    if !limits.is_empty() {
        out.write_str(",\"limits\":{")?;
        let mut first_unit = true;
        for unit in [
            Unit::Bytes,
            Unit::Graphemes,
            Unit::Scalars,
            Unit::Utf16Units,
        ] {
            let bounds = limits.get(unit);
            if bounds.is_empty() {
                continue;
            }
            if !first_unit {
                out.write_char(',')?;
            }
            first_unit = false;
            write_jcs_string(unit.id(), out)?;
            out.write_str(":{")?;
            let mut first_bound = true;
            if let Some(max) = bounds.max {
                write!(out, "\"max\":{max}")?;
                first_bound = false;
            }
            if let Some(min) = bounds.min {
                if !first_bound {
                    out.write_char(',')?;
                }
                write!(out, "\"min\":{min}")?;
            }
            out.write_char('}')?;
        }
        out.write_char('}')?;
    }

    out.write_str(",\"repertoire\":{\"mode\":")?;
    match policy.repertoire().pack_set() {
        None => out.write_str("\"unrestricted\"}")?,
        Some(packs) => {
            out.write_str("\"packs\",\"packs\":[")?;
            for (i, pack) in packs.iter().enumerate() {
                if i > 0 {
                    out.write_char(',')?;
                }
                write_jcs_string(pack.as_str(), out)?;
            }
            out.write_str("]}")?;
        }
    }

    out.write_str(",\"rules\":[")?;
    let policy_rules = policy.rules();
    if policy_rules.is_sorted_by_key(|a| a.id) {
        write_canonical_rule_entries(policy_rules, out)?;
    } else {
        let mut rules: Vec<RuleEntry> = Vec::new();
        rules
            .try_reserve_exact(policy_rules.len())
            .map_err(|_| fmt::Error)?;
        rules.extend_from_slice(policy_rules);
        rules.sort_unstable_by_key(|a| a.id);
        write_canonical_rule_entries(&rules, out)?;
    }
    out.write_str("],\"schema\":1,\"semantics\":\"core@1\"}")
}

fn write_canonical_rule_entries(rules: &[RuleEntry], out: &mut impl fmt::Write) -> fmt::Result {
    for (i, entry) in rules.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"action\":")?;
        write_jcs_string(entry.action.as_str(), out)?;
        out.write_str(",\"id\":")?;
        write_jcs_string(entry.id.as_str(), out)?;
        out.write_str(",\"stages\":[")?;
        for (j, stage) in entry.stages.iter().enumerate() {
            if j > 0 {
                out.write_char(',')?;
            }
            write_jcs_string(stage.as_str(), out)?;
        }
        out.write_str("]}")?;
    }
    Ok(())
}
