//! The serde helper for text-policy fields, and the application's own checks beside them.
//!
//! [`Admitted<F>`] is a string that deserializes only as the accepted text of field `F`'s pinned
//! policy: a refusal is a serde error whose message holds every violation, one per line, as
//! [`text_policy::field::FieldError`] writes it. Copy it into an application; it needs serde and
//! text-policy only.

use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

use serde::de::{Deserialize, Deserializer, Error as _};
use text_policy::field::Field;

/// A field: its pinned policy, read once.
pub trait FieldSpec {
    fn field() -> &'static Field;
}

/// The accepted text of field `F`.
pub struct Admitted<F>(String, PhantomData<F>);

impl<F> Admitted<F> {
    pub fn into_string(self) -> String {
        self.0
    }
}

impl<F> Deref for Admitted<F> {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl<F> fmt::Debug for Admitted<F> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(out)
    }
}

impl<'de, F: FieldSpec> Deserialize<'de> for Admitted<F> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        F::field()
            .admit(&raw)
            .map(|accepted| Self(accepted, PhantomData))
            .map_err(D::Error::custom)
    }
}

/// An email address: an ASCII local part and a domain name in its IDNA (UTS #46) ASCII form.
/// text-policy does not validate addresses.
#[derive(Debug)]
pub struct EmailAddress(pub String);

impl<'de> Deserialize<'de> for EmailAddress {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        email_address(&String::deserialize(deserializer)?)
            .map(Self)
            .map_err(D::Error::custom)
    }
}

// The local part is a dot-atom of ASCII (RFC 5322 section 3.4.1); an internationalized local part
// needs SMTPUTF8 from every server on the way, which this grammar does not assume.
fn atext(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+/=?^_`{|}~-".contains(&byte)
}

fn ldh_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    (1..=63).contains(&bytes.len())
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && bytes.first() != Some(&b'-')
        && bytes.last() != Some(&b'-')
}

pub fn email_address(value: &str) -> Result<String, String> {
    let Some((local, domain)) = value.rsplit_once('@') else {
        return Err("is not an email address with an ASCII local part [address:syntax]".into());
    };
    if local.len() > 64
        || local
            .split('.')
            .any(|part| part.is_empty() || !part.bytes().all(atext))
    {
        return Err("is not an email address with an ASCII local part [address:syntax]".into());
    }
    // UTS #46 processing, nontransitional, as browsers map domain names.
    let ascii = idna::domain_to_ascii(domain).unwrap_or_default();
    let labels: Vec<&str> = ascii.split('.').collect();
    if ascii.is_empty()
        || ascii.len() > 253
        || labels.len() < 2
        || !labels.iter().all(|label| ldh_label(label))
    {
        return Err(
            "has a domain name that is not valid under IDNA (UTS #46) [address:domain]".into(),
        );
    }
    Ok(format!("{local}@{ascii}"))
}

/// An account name: 3 to 32 of a-z, 0-9 and _; never repaired, so the name is what was typed.
#[derive(Debug)]
pub struct AccountName(pub String);

impl<'de> Deserialize<'de> for AccountName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        if (3..=32).contains(&value.len())
            && value
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
        {
            Ok(Self(value))
        } else {
            Err(D::Error::custom(
                "must be 3 to 32 of a-z, 0-9 and _ [account:syntax]",
            ))
        }
    }
}

/// A list of tags, each the accepted text of field `F`, at most `MAX` and none twice. serde errors
/// have no place for a list item, so an item's violations start with `[INDEX] `.
#[derive(Debug)]
pub struct Tags<F, const MAX: usize>(pub Vec<String>, PhantomData<F>);

impl<'de, F: FieldSpec, const MAX: usize> Deserialize<'de> for Tags<F, MAX> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Vec::<String>::deserialize(deserializer)?;
        let mut tags = Vec::with_capacity(raw.len());
        let mut problems = Vec::new();
        for (index, entry) in raw.iter().enumerate() {
            match F::field().admit(entry) {
                Ok(tag) => tags.push(tag),
                Err(error) => problems.extend(
                    error
                        .violations()
                        .iter()
                        .map(|found| format!("[{index}] {found}")),
                ),
            }
        }
        if !problems.is_empty() {
            return Err(D::Error::custom(problems.join("\n")));
        }
        if tags.len() > MAX {
            return Err(D::Error::custom(format!(
                "has {} tags, at most {MAX} [tags:max]",
                tags.len()
            )));
        }
        for (index, tag) in tags.iter().enumerate() {
            if let Some(first) = tags
                .get(..index)
                .and_then(|before| before.iter().position(|seen| seen == tag))
            {
                return Err(D::Error::custom(format!(
                    "has the tag '{tag}' twice (items {first} and {index}) [tags:duplicate]"
                )));
            }
        }
        Ok(Self(tags, PhantomData))
    }
}
