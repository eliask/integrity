//! A strict JSON reader limited to integers, and an RFC 8785 (JCS) writer. The library, the
//! `text-inspect` command, the tests and the debugger all include this one file; it is not part of
//! the public API.

use std::cmp::Ordering;
use std::fmt;

/// The largest integer that JSON readers in every binding represent exactly (`2^53 - 1`).
pub const MAX_INT: u64 = (1u64 << 53) - 1;

/// Compare strings lexicographically by UTF-16 code unit sequence (RFC 8785 §3.2.3).
pub fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Write a string for a report a person or a terminal reads, not for a canonical form: as JSON
/// escapes it, and DEL and the C1 controls (U+007F..=U+009F) too, so no raw control byte reaches
/// the output; with `ascii`, every other non-ASCII scalar as `\uXXXX` as well.
pub fn write_report_string(
    out: &mut (impl fmt::Write + ?Sized),
    value: &str,
    ascii: bool,
) -> fmt::Result {
    out.write_char('"')?;
    for c in value.chars() {
        match c {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            '\x08' => out.write_str("\\b")?,
            '\t' => out.write_str("\\t")?,
            '\n' => out.write_str("\\n")?,
            '\x0C' => out.write_str("\\f")?,
            '\r' => out.write_str("\\r")?,
            '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}' => write!(out, "\\u{:04x}", u32::from(c))?,
            c if ascii && !c.is_ascii() => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{unit:04x}")?;
                }
            }
            c => out.write_char(c)?,
        }
    }
    out.write_char('"')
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

/// Resource bounds enforced while parsing, before any value is built.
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

/// Why a JSON text was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonError {
    LimitExceeded,
    InvalidJson,
    InvalidString,
    DuplicateKey,
    InvalidInteger,
    IntegerOutOfRange,
    AllocationFailed,
}

impl fmt::Display for JsonError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::LimitExceeded => "JSON text exceeds its parsing limits",
            Self::InvalidJson => "invalid UTF-8 or JSON syntax",
            Self::InvalidString => "invalid UTF-16 surrogate escape in JSON string",
            Self::DuplicateKey => "duplicate JSON object key",
            Self::InvalidInteger => "JSON number must be a non-negative decimal integer",
            Self::IntegerOutOfRange => "integer exceeds 0..=9007199254740991",
            Self::AllocationFailed => "memory allocation failed",
        })
    }
}

impl std::error::Error for JsonError {}

fn try_push_vec<T>(vec: &mut Vec<T>, item: T) -> Result<(), JsonError> {
    if vec.len() == vec.capacity() {
        let extra = vec.len().max(4);
        if vec.try_reserve_exact(extra).is_err() {
            vec.try_reserve_exact(1)
                .map_err(|_| JsonError::AllocationFailed)?;
        }
    }
    vec.push(item);
    Ok(())
}

fn try_push_str(out: &mut String, s: &str) -> Result<(), JsonError> {
    out.try_reserve(s.len())
        .map_err(|_| JsonError::AllocationFailed)?;
    out.push_str(s);
    Ok(())
}

fn try_push_char(out: &mut String, ch: char) -> Result<(), JsonError> {
    out.try_reserve(ch.len_utf8())
        .map_err(|_| JsonError::AllocationFailed)?;
    out.push(ch);
    Ok(())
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

    pub fn insert_unique(&mut self, key: String, value: JcsValue) -> Result<(), JsonError> {
        match self.entries.binary_search_by(|(k, _)| cmp_utf16(k, &key)) {
            Ok(_) => Err(JsonError::DuplicateKey),
            Err(pos) => {
                if self.entries.len() == self.entries.capacity() {
                    let extra = self.entries.len().max(4);
                    if self.entries.try_reserve_exact(extra).is_err() {
                        self.entries
                            .try_reserve_exact(1)
                            .map_err(|_| JsonError::AllocationFailed)?;
                    }
                }
                self.entries.insert(pos, (key, value));
                Ok(())
            }
        }
    }
}

/// Validated JSON integer in `0..=MAX_INT`.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct JcsInt(u64);

impl JcsInt {
    /// Construct a validated integer when `value <= MAX_INT`.
    pub const fn new(value: u64) -> Option<Self> {
        if value <= MAX_INT {
            Some(Self(value))
        } else {
            None
        }
    }

    /// Return the underlying integer value (`<= MAX_INT`).
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for JcsInt {
    type Error = JsonError;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or(JsonError::IntegerOutOfRange)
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

/// A JSON value whose numbers are integers in `0..=MAX_INT`.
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
    /// Construct a validated [`JcsValue::Integer`] when `value <= MAX_INT`.
    pub const fn integer(value: u64) -> Result<Self, JsonError> {
        match JcsInt::new(value) {
            Some(int) => Ok(Self::Integer(int)),
            None => Err(JsonError::IntegerOutOfRange),
        }
    }
    /// Parse strict UTF-8 JSON bytes using default [`ParseLimits`].
    pub fn parse(bytes: &[u8]) -> Result<Self, JsonError> {
        Self::parse_with_limits(bytes, ParseLimits::default())
    }

    /// Parse a UTF-8 JSON string using default [`ParseLimits`].
    pub fn parse_str(json: &str) -> Result<Self, JsonError> {
        Self::parse(json.as_bytes())
    }

    /// Parse strict UTF-8 JSON bytes enforcing `limits` before set normalization.
    pub fn parse_with_limits(bytes: &[u8], limits: ParseLimits) -> Result<Self, JsonError> {
        if bytes.len() > limits.max_input_bytes {
            return Err(JsonError::LimitExceeded);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| JsonError::InvalidJson)?;
        if text.starts_with('\u{FEFF}') {
            return Err(JsonError::InvalidJson);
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
            return Err(JsonError::InvalidJson);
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

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), JsonError> {
        for &expected in lit {
            match self.peek() {
                Some(b) if b == expected => self.pos += 1,
                _ => return Err(JsonError::InvalidJson),
            }
        }
        Ok(())
    }

    fn parse_value(&mut self, depth: usize) -> Result<JcsValue, JsonError> {
        let Some(b) = self.peek() else {
            return Err(JsonError::InvalidJson);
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
                    return Err(JsonError::LimitExceeded);
                }
                self.parse_array(depth + 1)
            }
            b'{' => {
                if depth >= self.limits.max_depth {
                    return Err(JsonError::LimitExceeded);
                }
                self.parse_object(depth + 1)
            }
            b'-' => self.parse_negative_number(),
            b'0'..=b'9' => self.parse_integer().map(JcsValue::Integer),
            _ => Err(JsonError::InvalidJson),
        }
    }

    fn consume_frac_and_exp(&mut self) -> Result<bool, JsonError> {
        let mut saw_non_int = false;
        if self.peek() == Some(b'.') {
            saw_non_int = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::InvalidJson);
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
                return Err(JsonError::InvalidJson);
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(saw_non_int)
    }

    fn parse_negative_number(&mut self) -> Result<JcsValue, JsonError> {
        self.pos += 1; // '-'
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(JsonError::InvalidJson);
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(JsonError::InvalidJson),
        }
        let _ = self.consume_frac_and_exp()?;
        Err(JsonError::InvalidInteger)
    }

    fn parse_integer(&mut self) -> Result<JcsInt, JsonError> {
        let Some(first) = self.peek() else {
            return Err(JsonError::InvalidJson);
        };
        if first == b'0' {
            self.pos += 1;
            if matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::InvalidJson);
            }
            if self.consume_frac_and_exp()? {
                return Err(JsonError::InvalidInteger);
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
                    Some(v) if v <= MAX_INT => value = v,
                    _ => out_of_range = true,
                }
            }
            self.pos += 1;
        }

        if self.consume_frac_and_exp()? {
            return Err(JsonError::InvalidInteger);
        }
        if out_of_range {
            return Err(JsonError::IntegerOutOfRange);
        }
        JcsInt::try_from(value)
    }

    fn parse_hex4(&mut self) -> Result<u16, JsonError> {
        let mut acc = 0u16;
        for _ in 0..4 {
            let Some(b) = self.peek() else {
                return Err(JsonError::InvalidJson);
            };
            let nib = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(JsonError::InvalidJson),
            };
            acc = (acc << 4) | u16::from(nib);
            self.pos += 1;
        }
        Ok(acc)
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        if self.peek() != Some(b'"') {
            return Err(JsonError::InvalidJson);
        }
        self.pos += 1;

        let mut out = String::new();
        let mut chunk_start = self.pos;

        while let Some(b) = self.peek() {
            if b == b'"' {
                if let Some(bytes) = self.src.get(chunk_start..self.pos)
                    && !bytes.is_empty()
                {
                    let s = std::str::from_utf8(bytes).map_err(|_| JsonError::InvalidJson)?;
                    try_push_str(&mut out, s)?;
                }
                self.pos += 1;
                return Ok(out);
            }
            if b < 0x20 {
                return Err(JsonError::InvalidJson);
            }
            if b == b'\\' {
                if let Some(bytes) = self.src.get(chunk_start..self.pos)
                    && !bytes.is_empty()
                {
                    let s = std::str::from_utf8(bytes).map_err(|_| JsonError::InvalidJson)?;
                    try_push_str(&mut out, s)?;
                }
                self.pos += 1;
                let Some(esc) = self.peek() else {
                    return Err(JsonError::InvalidJson);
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
                                return Err(JsonError::InvalidString);
                            }
                            self.pos += 2;
                            let u2 = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&u2) {
                                return Err(JsonError::InvalidString);
                            }
                            let cp = 0x10000
                                + (((u32::from(u1) - 0xD800) << 10) | (u32::from(u2) - 0xDC00));
                            let ch = char::from_u32(cp).ok_or(JsonError::InvalidString)?;
                            try_push_char(&mut out, ch)?;
                        } else if (0xDC00..=0xDFFF).contains(&u1) {
                            return Err(JsonError::InvalidString);
                        } else {
                            let ch =
                                char::from_u32(u32::from(u1)).ok_or(JsonError::InvalidString)?;
                            try_push_char(&mut out, ch)?;
                        }
                    }
                    _ => return Err(JsonError::InvalidJson),
                }
                chunk_start = self.pos;
                continue;
            }
            self.pos += 1;
        }

        Err(JsonError::InvalidJson)
    }

    fn parse_array(&mut self, depth: usize) -> Result<JcsValue, JsonError> {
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
                return Err(JsonError::LimitExceeded);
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
                _ => return Err(JsonError::InvalidJson),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JcsValue, JsonError> {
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
                return Err(JsonError::InvalidJson);
            }
            self.members_seen = self.members_seen.saturating_add(1);
            if self.members_seen > self.limits.max_json_members {
                return Err(JsonError::LimitExceeded);
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(JsonError::InvalidJson);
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
                _ => return Err(JsonError::InvalidJson),
            }
        }
    }
}
