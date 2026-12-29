//! The installed editions. Each pairs bounded-unicode's tables for an edition with text-policy's
//! tables generated from the same inputs, and the pairing is checked when the crate compiles:
//! the same edition ID and manifest digest, and the Unicode data the enabled features need. Every
//! [`Edition`] value comes from this registry, so no operation can run one edition's Unicode data
//! with another edition's packs, styled table, script lists or fast path.

// A build with no edition feature installs nothing, so the installation helpers go unused.
#![cfg_attr(
    not(any(feature = "edition-u18", edition_fixture)),
    allow(dead_code, unused_macros)
)]

use std::fmt;
use std::hash::{Hash, Hasher};

use bounded_unicode::ScriptSet;

use crate::{Classes, DecompositionTag};

/// text-policy's generated tables for one edition.
pub(crate) struct PolicyTables {
    pub(crate) styled_compatibility: &'static [(u32, u32, Option<DecompositionTag>)],
    pub(crate) styled_bmp_pages: [u64; 4],
    pub(crate) width_forms: &'static [(u32, u32, bool)],
    pub(crate) width_bmp_pages: [u64; 4],
    /// Scalars with the Emoji property.
    #[cfg(feature = "emoji-data")]
    pub(crate) emoji: &'static [(u32, u32, bool)],
    /// Scalars with the Emoji_Modifier property.
    pub(crate) emoji_modifiers: &'static [(u32, u32, bool)],
    /// Scalars with the Prepended_Concatenation_Mark property.
    pub(crate) prepended_concatenation_marks: &'static [(u32, u32, bool)],
    /// The Latin ligatures and the letters of their compatibility decomposition.
    pub(crate) latin_ligatures: &'static [(u32, &'static str)],
    pub(crate) latin_ligatures_bounds: (u32, u32),
    /// Scalars the review notes as compatibility characters.
    pub(crate) compatibility_notes: &'static [(u32, u32, bool)],
    pub(crate) word_script_groups: &'static [ScriptSet],
    pub(crate) joining_scripts: ScriptSet,
    pub(crate) unspaced_scripts: ScriptSet,
    /// The scripts the rules name, resolved once for the edition.
    pub(crate) scripts: NamedScripts,
    /// The non-ASCII symbols each pack admits, as a bit per pack: bit 0 for `arabic-script`, then
    /// `latin-text`, `greek-text`, `cyrillic-text` and `east-asian-text`.
    pub(crate) pack_symbols: &'static [(u32, u32, u8)],
    #[cfg(feature = "pack-arabic-script")]
    pub(crate) arabic_script_letters: &'static [(u32, u32, bool)],
    #[cfg(feature = "pack-latin-text")]
    pub(crate) latin_letters: &'static [(u32, u32, bool)],
    #[cfg(feature = "pack-greek-text")]
    pub(crate) greek_letters: &'static [(u32, u32, bool)],
    #[cfg(feature = "pack-cyrillic-text")]
    pub(crate) cyrillic_letters: &'static [(u32, u32, bool)],
    #[cfg(feature = "pack-east-asian-text")]
    pub(crate) east_asian_letters_index: &'static [u8],
    #[cfg(feature = "pack-east-asian-text")]
    pub(crate) east_asian_letters_pages: &'static [[u8; 64]],
    #[cfg(any(
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    pub(crate) marked_marks: &'static [u16],
    #[cfg(feature = "pack-latin-text")]
    pub(crate) latin_marked: &'static [u32],
    #[cfg(feature = "pack-greek-text")]
    pub(crate) greek_marked: &'static [u32],
    #[cfg(feature = "pack-cyrillic-text")]
    pub(crate) cyrillic_marked: &'static [u32],
    #[cfg(feature = "pack-east-asian-text")]
    pub(crate) east_asian_marked: &'static [u32],
    pub(crate) skim_pages: &'static [[u8; 64]],
    pub(crate) skim_base: crate::compiled_skim::StaticSkimBase,
    #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
    pub(crate) skim_prose_top: Option<&'static [u16]>,
    #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
    pub(crate) skim_label_top: Option<&'static [u16]>,
    #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
    pub(crate) skim_source_top: Option<&'static [u16]>,
    #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
    pub(crate) skim_review_top: Option<&'static [u16]>,
}

/// One installed edition: its Unicode backend and its policy tables.
pub(crate) struct InstalledEdition {
    unicode: bounded_unicode::Edition,
    tables: PolicyTables,
    plan_cache: std::sync::Mutex<crate::profile::PlanCache>,
}

impl InstalledEdition {
    /// Pair `unicode` with `tables` generated for edition `id` with manifest `digest`. A mismatch
    /// stops compilation, since running one edition's tables with another's Unicode data would
    /// change verdicts silently.
    const fn check(
        unicode: bounded_unicode::Edition,
        id: &str,
        digest: &str,
        tables: PolicyTables,
    ) -> Self {
        assert!(
            crate::str_eq(unicode.id(), id),
            "policy tables are for another edition"
        );
        assert!(
            crate::str_eq(unicode.digest(), digest),
            "policy tables are for another edition manifest"
        );
        assert!(
            !cfg!(feature = "emoji-data") || unicode.has_emoji_data(),
            "emoji-data needs the edition's emoji tables"
        );
        assert!(
            !cfg!(feature = "ivd-data") || unicode.has_ivd_data(),
            "ivd-data needs the edition's IVD tables"
        );
        assert!(
            !cfg!(feature = "scalar-names") || unicode.has_scalar_names(),
            "scalar-names needs the edition's name tables"
        );
        assert!(
            !cfg!(feature = "anatomy") || unicode.has_anatomy(),
            "anatomy needs the edition's anatomy tables"
        );
        assert!(
            tables.word_script_groups.len() < u32::BITS as usize,
            "word script groups are tracked in a u32"
        );
        Self {
            unicode,
            tables,
            plan_cache: std::sync::Mutex::new(crate::profile::PlanCache::new()),
        }
    }
}

/// The scripts that rules and the review name in their definitions, resolved for one edition when
/// the crate compiles, so no per-scalar test looks a script up by name. A name the edition lacks
/// resolves to no script, so the test it belongs to never holds under that edition.
#[derive(Clone, Copy)]
pub(crate) struct NamedScripts {
    pub(crate) arabic: ScriptSet,
    pub(crate) bengali: ScriptSet,
    pub(crate) cyrillic: ScriptSet,
    pub(crate) egyptian: ScriptSet,
    pub(crate) greek: ScriptSet,
    pub(crate) hebrew: ScriptSet,
    pub(crate) latin: ScriptSet,
    pub(crate) ogham: ScriptSet,
    pub(crate) ol_chiki: ScriptSet,
    pub(crate) sinhala: ScriptSet,
    /// Han, Hiragana, Katakana, Hangul and Bopomofo.
    pub(crate) cjk: ScriptSet,
    /// Thai, Khmer, Lao and Myanmar, written without spaces between words.
    pub(crate) southeast_asian: ScriptSet,
    /// Han, Hiragana and Katakana.
    pub(crate) japanese: ScriptSet,
    /// Hiragana and Katakana.
    pub(crate) kana: ScriptSet,
}

impl NamedScripts {
    const fn resolve(unicode: bounded_unicode::Edition) -> Self {
        Self {
            arabic: named_scripts(unicode, &["Arab"]),
            bengali: named_scripts(unicode, &["Beng"]),
            cyrillic: named_scripts(unicode, &["Cyrl"]),
            egyptian: named_scripts(unicode, &["Egyp"]),
            greek: named_scripts(unicode, &["Grek"]),
            hebrew: named_scripts(unicode, &["Hebr"]),
            latin: named_scripts(unicode, &["Latn"]),
            ogham: named_scripts(unicode, &["Ogam"]),
            ol_chiki: named_scripts(unicode, &["Olck"]),
            sinhala: named_scripts(unicode, &["Sinh"]),
            cjk: named_scripts(unicode, &["Hani", "Hira", "Kana", "Hang", "Bopo"]),
            southeast_asian: named_scripts(unicode, &["Thai", "Khmr", "Laoo", "Mymr"]),
            japanese: named_scripts(unicode, &["Hani", "Hira", "Kana"]),
            kana: named_scripts(unicode, &["Hira", "Kana"]),
        }
    }
}

/// The scripts among `names` that `unicode` defines.
const fn named_scripts(unicode: bounded_unicode::Edition, names: &[&str]) -> ScriptSet {
    let mut set = ScriptSet::EMPTY;
    let mut rest = names;
    while let [name, tail @ ..] = rest {
        if let Some(script) = unicode.script_from_name(name) {
            set = set.insert(script);
        }
        rest = tail;
    }
    set
}

/// Resolve script names in a generated list against the edition that defines them. A name the
/// edition lacks stops compilation.
const fn script_set(unicode: bounded_unicode::Edition, names: &[&str]) -> ScriptSet {
    let resolved = unicode.script_set_from_names(names);
    assert!(
        resolved.is_some(),
        "a generated script name is not a script of its edition"
    );
    match resolved {
        Some(set) => set,
        None => ScriptSet::EMPTY,
    }
}

const fn script_sets<const N: usize>(
    unicode: bounded_unicode::Edition,
    groups: &[&[&str]],
) -> [ScriptSet; N] {
    assert!(groups.len() == N);
    let mut out = [ScriptSet::EMPTY; N];
    let mut dst: &mut [ScriptSet] = &mut out;
    let mut src = groups;
    while let ([names, src_tail @ ..], [slot, dst_tail @ ..]) = (src, dst) {
        *slot = script_set(unicode, names);
        src = src_tail;
        dst = dst_tail;
    }
    out
}

/// Compute a 256-bit bitmap over BMP pages (`cp >> 8` in `0..256`) touched by any range in `table`.
#[allow(clippy::indexing_slicing)] // All page/word indices are masked to 0..256 / 0..4.
const fn bmp_pages_for_ranges<T: Copy>(table: &[(u32, u32, T)]) -> [u64; 4] {
    let mut pages = [0u64; 4];
    let mut i = 0usize;
    while i < table.len() {
        let (start, end, _) = table[i];
        if start < 0x10000 {
            let p_start = (start >> 8) as usize;
            let p_end = if end >= 0x10000 {
                255usize
            } else {
                (end >> 8) as usize
            };
            let mut p = p_start;
            while p <= p_end {
                pages[p / 64] |= 1u64 << (p % 64);
                p += 1;
            }
        }
        i += 1;
    }
    pages
}

#[inline]
pub(crate) const fn bmp_page_hit(pages: &[u64; 4], scalar: char) -> bool {
    let cp = scalar as u32;
    if cp >= 0x10000 {
        return true;
    }
    let page = (cp >> 8) as usize;
    let word = match page / 64 {
        0 => pages[0],
        1 => pages[1],
        2 => pages[2],
        _ => pages[3],
    };
    (word & (1u64 << (page % 64))) != 0
}

#[allow(clippy::indexing_slicing)] // Loop condition guarantees `i < table.len()`.
const fn ligature_bounds(table: &[(u32, &str)]) -> (u32, u32) {
    if table.is_empty() {
        return (1, 0);
    }
    let mut lo = u32::MAX;
    let mut hi = 0u32;
    let mut i = 0usize;
    while i < table.len() {
        let cp = table[i].0;
        if cp < lo {
            lo = cp;
        }
        if cp > hi {
            hi = cp;
        }
        i += 1;
    }
    (lo, hi)
}

/// Install the edition whose generated text-policy tables are in module `$tables`, with
/// bounded-unicode backend `$unicode`.
macro_rules! install {
    ($name:ident, $groups:ident, $unicode:expr, $tables:ident) => {
        static $groups: [ScriptSet; crate::$tables::WORD_SCRIPT_GROUPS.len()] =
            script_sets($unicode, crate::$tables::WORD_SCRIPT_GROUPS);

        static $name: InstalledEdition = InstalledEdition::check(
            $unicode,
            crate::$tables::EDITION_ID,
            crate::$tables::EDITION_DIGEST,
            PolicyTables {
                styled_compatibility: crate::$tables::STYLED_COMPATIBILITY,
                styled_bmp_pages: bmp_pages_for_ranges(crate::$tables::STYLED_COMPATIBILITY),
                width_forms: crate::$tables::WIDTH_FORMS,
                width_bmp_pages: bmp_pages_for_ranges(crate::$tables::WIDTH_FORMS),
                #[cfg(feature = "emoji-data")]
                emoji: crate::$tables::EMOJI,
                emoji_modifiers: crate::$tables::EMOJI_MODIFIERS,
                prepended_concatenation_marks: crate::$tables::PREPENDED_CONCATENATION_MARKS,
                latin_ligatures: crate::$tables::LATIN_LIGATURES,
                latin_ligatures_bounds: ligature_bounds(crate::$tables::LATIN_LIGATURES),
                compatibility_notes: crate::$tables::COMPATIBILITY_NOTES,
                word_script_groups: &$groups,
                joining_scripts: script_set($unicode, crate::$tables::JOINING_SCRIPTS),
                unspaced_scripts: script_set($unicode, crate::$tables::UNSPACED_SCRIPTS),
                scripts: NamedScripts::resolve($unicode),
                pack_symbols: crate::$tables::PACK_SYMBOLS,
                #[cfg(feature = "pack-arabic-script")]
                arabic_script_letters: crate::$tables::ARABIC_SCRIPT_LETTERS,
                #[cfg(feature = "pack-latin-text")]
                latin_letters: crate::$tables::LATIN_LETTERS,
                #[cfg(feature = "pack-greek-text")]
                greek_letters: crate::$tables::GREEK_LETTERS,
                #[cfg(feature = "pack-cyrillic-text")]
                cyrillic_letters: crate::$tables::CYRILLIC_LETTERS,
                #[cfg(feature = "pack-east-asian-text")]
                east_asian_letters_index: crate::$tables::EAST_ASIAN_LETTERS_INDEX,
                #[cfg(feature = "pack-east-asian-text")]
                east_asian_letters_pages: crate::$tables::EAST_ASIAN_LETTERS_PAGES,
                #[cfg(any(
                    feature = "pack-latin-text",
                    feature = "pack-greek-text",
                    feature = "pack-cyrillic-text",
                    feature = "pack-east-asian-text"
                ))]
                marked_marks: crate::$tables::MARKED_MARKS,
                #[cfg(feature = "pack-latin-text")]
                latin_marked: crate::$tables::LATIN_MARKED,
                #[cfg(feature = "pack-greek-text")]
                greek_marked: crate::$tables::GREEK_MARKED,
                #[cfg(feature = "pack-cyrillic-text")]
                cyrillic_marked: crate::$tables::CYRILLIC_MARKED,
                #[cfg(feature = "pack-east-asian-text")]
                east_asian_marked: crate::$tables::EAST_ASIAN_MARKED,
                skim_pages: crate::$tables::SKIM_PAGES,
                skim_base: crate::compiled_skim::StaticSkimBase {
                    top: crate::$tables::SKIM_BASE_TOP,
                    page_nonzero: crate::$tables::SKIM_BASE_PAGE_NONZERO,
                    ms_patch: crate::$tables::SKIM_BASE_MS_PATCH,
                    certs: crate::$tables::SKIM_BASE_CERTS,
                    full_runs: crate::$tables::SKIM_KILL_FULL_RUNS,
                    full_offs: crate::$tables::SKIM_KILL_FULL_OFFS,
                    singles: crate::$tables::SKIM_KILL_SINGLES,
                    single_offs: crate::$tables::SKIM_KILL_SINGLE_OFFS,
                    partial_pages: crate::$tables::SKIM_KILL_PARTIAL_PAGES,
                    partial_masks: crate::$tables::SKIM_KILL_PARTIAL_MASKS,
                    partial_offs: crate::$tables::SKIM_KILL_PARTIAL_OFFS,
                },
                #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
                skim_prose_top: Some(crate::$tables::SKIM_PROSE_TOP),
                #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
                skim_label_top: Some(crate::$tables::SKIM_LABEL_TOP),
                #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
                skim_source_top: Some(crate::$tables::SKIM_SOURCE_TOP),
                #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
                skim_review_top: Some(crate::$tables::SKIM_REVIEW_TOP),
            },
        );
    };
}

#[cfg(feature = "edition-u18")]
install!(
    U18,
    U18_GROUPS,
    bounded_unicode::Edition::U18,
    generated_properties
);

// The test-only fixture edition: edition-matrix test builds only, after every real edition.
#[cfg(edition_fixture)]
install!(
    TEST_FIXTURE,
    TEST_FIXTURE_GROUPS,
    bounded_unicode::Edition::TEST_FIXTURE,
    generated_properties_fixture
);

/// The installed editions, oldest first.
static INSTALLED: &[Edition] = &[
    #[cfg(feature = "edition-u18")]
    Edition(&U18),
    #[cfg(edition_fixture)]
    Edition(&TEST_FIXTURE),
];

/// Every edition this crate has tables for, oldest first, with the Cargo feature that installs
/// it, so that a policy naming one this build leaves out can say which feature to enable.
const KNOWN: &[(&str, &str)] = &[("u18.0r1", "edition-u18")];

/// The edition ID and the Cargo feature that would install it, if this crate knows the edition
/// `id` but this build leaves it out.
pub(crate) fn disabled_feature(id: &str) -> Option<(&'static str, &'static str)> {
    if Edition::from_id(id).is_some() {
        return None;
    }
    KNOWN.iter().find(|(known, _)| *known == id).copied()
}

/// Parsed components of an edition ID or selector (`u<major>[.<minor>][r<rev>]`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EditionSelector<'a> {
    major: &'a str,
    minor: Option<&'a str>,
    rev: Option<&'a str>,
}

fn is_uint(s: &str) -> bool {
    s == "0" || is_positive(s)
}

fn is_positive(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes.next().is_some_and(|b| matches!(b, b'1'..=b'9')) && bytes.all(|b| b.is_ascii_digit())
}

fn parse_edition_selector(spec: &str) -> Option<EditionSelector<'_>> {
    let rest = spec.strip_prefix('u')?;
    if let Some((ver, rev)) = rest.split_once('r') {
        let (major, minor) = ver.split_once('.')?;
        if !is_positive(major) || !is_uint(minor) || !is_positive(rev) {
            return None;
        }
        return Some(EditionSelector {
            major,
            minor: Some(minor),
            rev: Some(rev),
        });
    }
    if let Some((major, minor)) = rest.split_once('.') {
        if !is_positive(major) || !is_uint(minor) {
            return None;
        }
        return Some(EditionSelector {
            major,
            minor: Some(minor),
            rev: None,
        });
    }
    is_positive(rest).then_some(EditionSelector {
        major: rest,
        minor: None,
        rev: None,
    })
}

/// A pinned Unicode, Emoji and CLDR edition installed in this build, with text-policy's tables
/// for it.
///
/// Editions come only from the installed set: [`Edition::installed`], [`Edition::from_id`],
/// [`Edition::resolve`], [`Edition::newest`] or a named constant. A policy, inspection or count
/// runs with exactly its edition's data and explains its results with that edition's names,
/// categories and scripts.
#[derive(Clone, Copy)]
pub struct Edition(&'static InstalledEdition);

impl Edition {
    /// Unicode 18.0.0, Emoji 18.0 and CLDR 49 (`u18.0r1`).
    ///
    /// Named constants like `U18` refer to the latest revision of that major edition in this build.
    #[cfg(feature = "edition-u18")]
    pub const U18: Self = Self(&U18);

    /// Every edition installed in this build, oldest first.
    pub fn installed() -> &'static [Self] {
        INSTALLED
    }

    /// The newest installed edition: the default for interactive use when the user names none.
    /// Stored policies always name their exact edition.
    pub fn newest() -> Option<Self> {
        INSTALLED.last().copied()
    }

    /// The installed edition with exact canonical ID `id` (such as `"u18.0r1"`). An edition this
    /// build does not install has no fallback. Short selectors such as `"u18"` return `None`; use
    /// [`Edition::resolve`] for typed inputs.
    pub fn from_id(id: &str) -> Option<Self> {
        INSTALLED.iter().copied().find(|edition| edition.id() == id)
    }

    /// Resolve a typed edition selector against the installed editions in registry order (latest
    /// installed last):
    ///
    /// - `"u18.0r1"` selects that exact edition (same as [`Edition::from_id`]);
    /// - `"u18.0"` selects the latest installed revision of major 18, minor 0;
    /// - `"u18"` selects the latest installed edition with major 18.
    pub fn resolve(spec: &str) -> Option<Self> {
        let sel = parse_edition_selector(spec)?;
        if sel.rev.is_some() {
            return Self::from_id(spec);
        }
        INSTALLED.iter().rev().copied().find(|edition| {
            let Some(ed) = parse_edition_selector(edition.id()) else {
                return false;
            };
            ed.major == sel.major && (sel.minor.is_none() || ed.minor == sel.minor)
        })
    }

    /// Canonical exact edition ID, such as `u18.0r1`.
    pub const fn id(self) -> &'static str {
        self.0.unicode.id()
    }

    /// Domain-separated SHA-256 hex digest of the edition manifest.
    pub const fn digest(self) -> &'static str {
        self.0.unicode.digest()
    }

    /// Canonical JCS JSON edition manifest.
    pub const fn manifest_json(self) -> &'static str {
        self.0.unicode.manifest_json()
    }

    /// Unicode Character Database release of this edition.
    pub const fn unicode_version(self) -> &'static str {
        self.0.unicode.unicode_version()
    }

    /// Unicode Emoji release of this edition.
    pub const fn emoji_version(self) -> &'static str {
        self.0.unicode.emoji_version()
    }

    /// CLDR release of this edition.
    pub const fn cldr_version(self) -> &'static str {
        self.0.unicode.cldr_version()
    }

    /// This edition's Unicode data in bounded-unicode: names, categories, scripts, segmentation
    /// and normalization, for a caller that reads Unicode properties directly, as the inspector's
    /// anatomy and the debugger do. bounded-unicode's API is its own and outside text-policy's
    /// compatibility promise.
    pub const fn unicode(self) -> bounded_unicode::Edition {
        self.0.unicode
    }

    /// The inspection classes of `scalar` under this edition.
    pub fn classes(self, scalar: char) -> Classes {
        Classes::for_edition(self.0.unicode, scalar)
    }

    pub(crate) const fn tables(self) -> &'static PolicyTables {
        &self.0.tables
    }

    pub(crate) const fn plan_cache(self) -> &'static std::sync::Mutex<crate::profile::PlanCache> {
        &self.0.plan_cache
    }
}

impl fmt::Debug for Edition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Edition").field(&self.id()).finish()
    }
}

impl fmt::Display for Edition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl PartialEq for Edition {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Edition {}

impl Hash for Edition {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_installed_edition_resolves_by_id_and_newest_is_last() {
        for &edition in Edition::installed() {
            assert_eq!(Edition::from_id(edition.id()), Some(edition));
            assert_eq!(disabled_feature(edition.id()), None);
        }
        assert_eq!(Edition::newest(), Edition::installed().last().copied());
        assert_eq!(Edition::from_id("u99.0r1"), None);
        assert_eq!(Edition::from_id("u18"), None);
        assert_eq!(Edition::from_id("u18.0"), None);
        assert_eq!(Edition::from_id("u18r1"), None);
        assert_eq!(disabled_feature("u99.0r1"), None);
        #[cfg(feature = "edition-u18")]
        {
            assert_eq!(Edition::from_id("u18.0r1"), Some(Edition::U18));
            assert_eq!(Edition::resolve("u18.0r1"), Some(Edition::U18));
            assert_eq!(Edition::resolve("u18.0"), Some(Edition::U18));
            assert_eq!(Edition::resolve("u18"), Some(Edition::U18));
            assert_eq!(Edition::resolve("u18.0r2"), None);
            assert_eq!(Edition::resolve("u18r1"), None);
            assert_eq!(Edition::resolve("u19"), None);
            assert_eq!(Edition::resolve("u018"), None);
        }
    }
}
