//! CLI and JSON assertions without adding a test dependency.
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Output, Stdio};

pub fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_text-inspect"))
}

pub fn pipe(args: &[&str], bytes: &[u8]) -> Output {
    let mut child = command()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start text-inspect");
    // A usage error exits before reading standard input, which closes the pipe.
    match child.stdin.take().expect("piped stdin").write_all(bytes) {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
            panic!("write input: {error}")
        }
        _ => {}
    }
    child.wait_with_output().expect("read child output")
}

#[derive(Debug, PartialEq, Eq)]
pub enum Json {
    Object(BTreeMap<String, Self>),
    Array(Vec<Self>),
    String(String),
    Number(usize),
    Bool(bool),
    Null,
}

impl Json {
    pub fn parse(bytes: &[u8]) -> Self {
        assert!(bytes.is_ascii(), "the wire format must be ASCII");
        let mut parser = Parser(bytes);
        let value = parser.value();
        parser.space();
        assert!(parser.0.is_empty());
        value
    }

    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(object) => object.get(key),
            _ => panic!("expected object for {key}"),
        }
    }

    pub fn field(&self, key: &str) -> &Self {
        self.get(key).unwrap_or_else(|| panic!("missing {key}"))
    }

    pub fn list(&self) -> &[Self] {
        match self {
            Self::Array(list) => list,
            _ => panic!("expected array"),
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::String(value) => value,
            _ => panic!("expected string"),
        }
    }

    pub fn num(&self) -> usize {
        match self {
            Self::Number(value) => *value,
            _ => panic!("expected number"),
        }
    }

    pub fn span(&self) -> std::ops::Range<usize> {
        let [start, end] = self.list() else {
            panic!("expected span")
        };
        start.num()..end.num()
    }
}

struct Parser<'a>(&'a [u8]);

impl Parser<'_> {
    fn take(&mut self, prefix: &[u8]) -> bool {
        if let Some(rest) = self.0.strip_prefix(prefix) {
            self.0 = rest;
            true
        } else {
            false
        }
    }

    fn space(&mut self) {
        self.0 = self.0.trim_ascii_start();
    }

    fn byte(&mut self) -> u8 {
        let (&first, rest) = self.0.split_first().expect("unexpected end of JSON");
        self.0 = rest;
        first
    }

    fn value(&mut self) -> Json {
        self.space();
        match self.0.first().copied() {
            Some(b'{') => {
                let mut object = BTreeMap::new();
                self.sequence(b'{', b'}', |parser| {
                    let key = parser.string();
                    parser.space();
                    assert!(parser.take(b":"));
                    assert!(object.insert(key, parser.value()).is_none());
                });
                Json::Object(object)
            }
            Some(b'[') => {
                let mut array = Vec::new();
                self.sequence(b'[', b']', |parser| array.push(parser.value()));
                Json::Array(array)
            }
            Some(b'"') => Json::String(self.string()),
            Some(b't') => {
                assert!(self.take(b"true"));
                Json::Bool(true)
            }
            Some(b'f') => {
                assert!(self.take(b"false"));
                Json::Bool(false)
            }
            Some(b'n') => {
                assert!(self.take(b"null"));
                Json::Null
            }
            Some(b'0'..=b'9') => {
                let end = self.0.iter().take_while(|b| b.is_ascii_digit()).count();
                let (number, rest) = self.0.split_at(end);
                assert!(end == 1 || number.first() != Some(&b'0'));
                self.0 = rest;
                Json::Number(
                    std::str::from_utf8(number)
                        .expect("digits")
                        .parse()
                        .expect("integer"),
                )
            }
            _ => panic!("unexpected JSON value"),
        }
    }

    fn sequence(&mut self, open: u8, close: u8, mut read: impl FnMut(&mut Self)) {
        assert_eq!(self.byte(), open);
        self.space();
        if self.take(&[close]) {
            return;
        }
        loop {
            self.space();
            read(self);
            self.space();
            if self.take(&[close]) {
                return;
            }
            assert!(self.take(b","));
        }
    }

    fn string(&mut self) -> String {
        assert!(self.take(b"\""));
        let mut units = Vec::new();
        loop {
            let unit = match self.byte() {
                b'"' => return String::from_utf16(&units).expect("valid JSON string"),
                b'\\' => match self.byte() {
                    b'"' => u16::from(b'"'),
                    b'\\' => u16::from(b'\\'),
                    b'/' => u16::from(b'/'),
                    b'b' => 0x08,
                    b'f' => 0x0C,
                    b'n' => u16::from(b'\n'),
                    b'r' => u16::from(b'\r'),
                    b't' => u16::from(b'\t'),
                    b'u' => {
                        let (hex, rest) = self.0.split_at(4);
                        self.0 = rest;
                        u16::from_str_radix(std::str::from_utf8(hex).expect("hex"), 16)
                            .expect("UTF-16 unit")
                    }
                    _ => panic!("unexpected escape"),
                },
                byte @ b' '..=b'~' => u16::from(byte),
                _ => panic!("unescaped byte"),
            };
            units.push(unit);
        }
    }
}
