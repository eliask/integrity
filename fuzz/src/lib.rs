use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use arbitrary::{Arbitrary, Unstructured};
use text_policy::stream::{StreamAccepted, StreamAdmission, StreamEncoding, StreamLocation};
use text_policy::{
    Accepted, Action, Admission, Attribution, BomMode, CheckPoint, Edition, LimitBounds, Location,
    OperationError, Options, PackId, PackSet, Policy, PolicyBuilder, PresetId, Reason, Repertoire,
    RuleId, Subject, Unit,
};

#[allow(dead_code)]
#[path = "../../text-policy/src/sha256.rs"]
pub mod sha256;

/// Compute the pinned `tp1:` checksum (first 16 lowercase hex chars of SHA-256).
pub fn pinned_with_checksum(body: &str) -> String {
    let hex = sha256::sha256_hex(body.as_bytes());
    format!("{body}:{}", &hex[..16])
}

#[derive(Clone, Copy, Debug, Arbitrary)]
pub enum FuzzBom {
    Default,
    Text,
    Strip,
}

#[derive(Clone, Copy, Debug, Arbitrary)]
pub enum FuzzAction {
    Permit,
    Reject,
    Repair,
}

impl FuzzAction {
    pub const fn to_action(self) -> Action {
        match self {
            Self::Permit => Action::Permit,
            Self::Reject => Action::Reject,
            Self::Repair => Action::Repair,
        }
    }
}

#[derive(Clone, Copy, Debug, Arbitrary)]
pub enum FuzzRepertoire {
    Unrestricted,
    SinglePack(u8),
    PackMask(u8),
    ExplicitScalars(u8),
}

#[derive(Clone, Copy, Debug, Arbitrary)]
pub struct FuzzLimit {
    pub unit_idx: u8,
    pub min: Option<u8>,
    pub max: Option<u8>,
}

#[derive(Clone, Debug, Arbitrary)]
pub struct FuzzPolicy {
    /// 0..=2 -> precompiled policy bank (fast path, ~75% of inputs), 3 -> cached custom policy.
    pub mode: u8,
    pub preset_idx: u8,
    pub single_rule_idx: u8,
    pub single_action_repair: bool,
    pub rule_actions: Vec<(u8, FuzzAction)>,
    pub repertoire: FuzzRepertoire,
    pub bom: FuzzBom,
    pub limits: Vec<FuzzLimit>,
}

/// Apply a rule action, falling back to `Reject` if the rule has no repair.
fn set_rule(mut builder: PolicyBuilder, rule: RuleId, action: Action) -> PolicyBuilder {
    let effective = if action == Action::Repair {
        let probe = PolicyBuilder::new(Edition::U18_0_2026)
            .action(rule, Action::Repair)
            .build();
        if probe.is_ok() {
            Action::Repair
        } else {
            Action::Reject
        }
    } else {
        action
    };
    builder = builder.action(rule, effective);
    builder
}

fn build_repertoire(rep: FuzzRepertoire) -> Repertoire {
    let packs = PackId::ALL;
    match rep {
        FuzzRepertoire::Unrestricted => Repertoire::unrestricted(),
        FuzzRepertoire::SinglePack(idx) => {
            let p = packs[usize::from(idx) % packs.len()];
            Repertoire::packs(PackSet::single(p))
        }
        FuzzRepertoire::PackMask(mask) => {
            let chosen: Vec<PackId> = packs
                .iter()
                .enumerate()
                .filter(|(i, _)| (mask & (1u8 << (i % 8))) != 0)
                .map(|(_, &p)| p)
                .collect();
            match PackSet::new(chosen) {
                Ok(set) => Repertoire::packs(set),
                Err(_) => Repertoire::unrestricted(),
            }
        }
        FuzzRepertoire::ExplicitScalars(_) => Repertoire::unrestricted(),
    }
}

type PolicyFactory = Box<dyn Fn() -> Option<Policy> + Send + Sync>;

fn build_policy_specs() -> Vec<PolicyFactory> {
    let edition = Edition::U18_0_2026;
    let mut specs: Vec<PolicyFactory> = Vec::new();
    fn push(specs: &mut Vec<PolicyFactory>, f: impl Fn() -> PolicyBuilder + Send + Sync + 'static) {
        specs.push(Box::new(move || f().build().ok()));
    }

    // All 3 presets with both BOM modes, unrestricted and key packs, plus small limits.
    for &preset in PresetId::ALL {
        for bom in [BomMode::Text, BomMode::StripEncodedSignature] {
            push(&mut specs, move || {
                PolicyBuilder::new(edition).preset(preset).bom(bom)
            });
        }
        for &pack in PackId::ALL {
            push(&mut specs, move || {
                PolicyBuilder::new(edition)
                    .preset(preset)
                    .repertoire(Repertoire::packs(PackSet::single(pack)))
            });
        }
        for (unit, max) in [
            (Unit::Bytes, 12),
            (Unit::Scalars, 8),
            (Unit::Utf16Units, 10),
            (Unit::Graphemes, 6),
        ] {
            push(&mut specs, move || {
                PolicyBuilder::new(edition).preset(preset).limit(
                    unit,
                    LimitBounds {
                        min: Some(1),
                        max: Some(max),
                    },
                )
            });
        }
    }

    // Permit-all policies with both BOM modes.
    for bom in [BomMode::Text, BomMode::StripEncodedSignature] {
        push(&mut specs, move || PolicyBuilder::new(edition).bom(bom));
    }

    // Every rule alone: Reject, and Repair (where supported), plus latin-text@1 / east-asian-text@1.
    for &rule in RuleId::ALL {
        push(&mut specs, move || {
            PolicyBuilder::new(edition).action(rule, Action::Reject)
        });
        push(&mut specs, move || {
            PolicyBuilder::new(edition)
                .action(rule, Action::Reject)
                .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)))
        });
        push(&mut specs, move || {
            PolicyBuilder::new(edition)
                .action(rule, Action::Reject)
                .repertoire(Repertoire::packs(PackSet::single(
                    PackId::EAST_ASIAN_TEXT_V1,
                )))
        });
        if rule.as_str() != "mixed-script-words@1" {
            // Try Repair; falls back cleanly in bank_get if unsupported.
            push(&mut specs, move || {
                let b = PolicyBuilder::new(edition).action(rule, Action::Repair);
                if b.clone().build().is_ok() {
                    b
                } else {
                    PolicyBuilder::new(edition).action(rule, Action::Reject)
                }
            });
        }
    }

    // Tricky custom combinations targeting skim table boundaries and stage interactions.
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::BLANK_V1, Action::Reject)
            .action(RuleId::OUTER_WHITESPACE_V1, Action::Repair)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::BLANK_V1, Action::Reject)
            .action(RuleId::BLANK_SUBSTITUTES_V1, Action::Permit)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::DETACHED_MARKS_V1, Action::Reject)
            .action(RuleId::EXCESSIVE_MARKS_V1, Action::Reject)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::CR_V1, Action::Repair)
            .action(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)
            .action(RuleId::REPEATED_SPACES_V1, Action::Repair)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .action(RuleId::EXCESSIVE_MARKS_V1, Action::Reject)
            .action(RuleId::DETACHED_MARKS_V1, Action::Reject)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .action(RuleId::INVISIBLES_V1, Action::Reject)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
            .repertoire(Repertoire::packs(
                PackSet::new([PackId::LATIN_TEXT_V1, PackId::CYRILLIC_TEXT_V1])
                    .expect("valid packset"),
            ))
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
            .repertoire(Repertoire::packs(
                PackSet::new([PackId::LATIN_TEXT_V1, PackId::GREEK_TEXT_V1])
                    .expect("valid packset"),
            ))
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .action(RuleId::EMOJI_V1, Action::Reject)
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .action(RuleId::TAG_PAYLOADS_V1, Action::Reject)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .preset(PresetId::PROSE_V1)
            .action(RuleId::NON_NFC_V1, Action::Permit)
            .action(RuleId::CR_V1, Action::Reject)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .preset(PresetId::SOURCE_V1)
            .action(RuleId::CR_V1, Action::Reject)
            .action(RuleId::LINE_END_WHITESPACE_V1, Action::Reject)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .preset(PresetId::LABEL_V1)
            .action(RuleId::BLANK_V1, Action::Permit)
            .action(RuleId::OUTER_WHITESPACE_V1, Action::Permit)
    });
    push(&mut specs, move || {
        PolicyBuilder::new(edition)
            .preset(PresetId::LABEL_V1)
            .repertoire_scalar_range('a', 'z')
            .repertoire_scalar(' ')
    });

    specs
}

struct LazyBank {
    specs: Vec<PolicyFactory>,
    slots: Vec<OnceLock<Policy>>,
}

fn policy_bank() -> &'static LazyBank {
    static BANK: OnceLock<LazyBank> = OnceLock::new();
    BANK.get_or_init(|| {
        let specs = build_policy_specs();
        let slots = (0..specs.len()).map(|_| OnceLock::new()).collect();
        LazyBank { specs, slots }
    })
}

fn bank_get(idx: usize) -> Policy {
    let bank = policy_bank();
    let i = idx % bank.specs.len();
    bank.slots[i]
        .get_or_init(|| {
            (bank.specs[i])().unwrap_or_else(|| {
                PolicyBuilder::new(Edition::U18_0_2026)
                    .preset(PresetId::PROSE_V1)
                    .build()
                    .expect("prose@1 always builds")
            })
        })
        .clone()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CustomKey {
    submode: u8,
    preset_idx: u8,
    actions: Vec<(u8, u8)>,
    rep_tag: u8,
    rep_val: u8,
    bom: u8,
    limits: Vec<(u8, Option<u8>, Option<u8>)>,
}

thread_local! {
    static CUSTOM_CACHE: RefCell<HashMap<CustomKey, Policy>> = RefCell::new(HashMap::new());
}

impl FuzzPolicy {
    pub fn build(&self) -> Policy {
        self.build_inner(true)
    }

    /// Build a policy without length limits (useful for complexity tests that expand inputs).
    pub fn build_unlimited(&self) -> Policy {
        self.build_inner(false)
    }

    fn build_inner(&self, allow_limits: bool) -> Policy {
        // ~75% fast lookup in the lazy precompiled policy bank (0 µs after first hit).
        if self.mode % 4 != 3 {
            let idx = usize::from(self.preset_idx)
                .wrapping_mul(31)
                .wrapping_add(usize::from(self.single_rule_idx))
                .wrapping_add(usize::from(self.single_action_repair) * 17);
            let p = bank_get(idx);
            if allow_limits {
                return p;
            }
            // Strip limits for complexity tests if the bank entry happened to carry one.
            return if p.to_string().contains(".min=") || p.to_string().contains(".max=") {
                bank_get(0)
            } else {
                p
            };
        }

        // ~25% arbitrary cached custom rule combinations.
        let mut actions: Vec<(u8, u8)> = self
            .rule_actions
            .iter()
            .take(10)
            .map(|&(idx, act)| {
                let r = idx % (RuleId::ALL.len() as u8);
                let a = match act {
                    FuzzAction::Permit => 0,
                    FuzzAction::Reject => 1,
                    FuzzAction::Repair => 2,
                };
                (r, a)
            })
            .collect();
        actions.sort_by_key(|&(r, _)| r);
        actions.dedup_by_key(|e| e.0);

        let (rep_tag, rep_val) = match self.repertoire {
            FuzzRepertoire::Unrestricted => (0, 0),
            FuzzRepertoire::SinglePack(i) => (1, i % (PackId::ALL.len() as u8)),
            FuzzRepertoire::PackMask(m) => (2, m),
            FuzzRepertoire::ExplicitScalars(s) => (3, s),
        };
        let bom_byte = match self.bom {
            FuzzBom::Default => 0,
            FuzzBom::Text => 1,
            FuzzBom::Strip => 2,
        };
        let limits: Vec<(u8, Option<u8>, Option<u8>)> = if allow_limits {
            self.limits
                .iter()
                .take(2)
                .map(|l| {
                    (
                        l.unit_idx % 4,
                        l.min.map(|v| v & 0x3F),
                        l.max.map(|v| v & 0x3F),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let key = CustomKey {
            submode: self.single_rule_idx % 3,
            preset_idx: self.preset_idx % (PresetId::ALL.len() as u8),
            actions,
            rep_tag,
            rep_val,
            bom: bom_byte,
            limits,
        };

        CUSTOM_CACHE.with(|cell| {
            let mut map = cell.borrow_mut();
            if let Some(existing) = map.get(&key) {
                return existing.clone();
            }
            let built = self.build_uncached_from_key(&key);
            if map.len() >= 512 {
                map.clear();
            }
            map.insert(key, built.clone());
            built
        })
    }

    fn build_uncached_from_key(&self, key: &CustomKey) -> Policy {
        let edition = Edition::U18_0_2026;
        let mut builder = PolicyBuilder::new(edition);
        if key.submode != 0 {
            let preset = PresetId::ALL[usize::from(key.preset_idx)];
            builder = builder.preset(preset);
        }
        for &(r_idx, a_byte) in &key.actions {
            let rule = RuleId::ALL[usize::from(r_idx)];
            let action = match a_byte {
                0 => Action::Permit,
                1 => Action::Reject,
                _ => Action::Repair,
            };
            builder = set_rule(builder, rule, action);
        }
        if key.rep_tag == 3 {
            let candidates: &[char] = &[
                'a', 'b', 'c', 'A', 'Z', '0', '9', ' ', '-', '_', '\u{00E9}', '\u{03B1}',
                '\u{0430}', '\u{0627}', '\u{4E2D}', '\u{3042}', '\u{AC00}',
            ];
            let mut added = false;
            let mut tmp = builder.clone();
            for (i, &ch) in candidates.iter().enumerate() {
                if (key.rep_val & (1u8 << (i % 8))) != 0 {
                    tmp = tmp.repertoire_scalar(ch);
                    added = true;
                }
            }
            if added && tmp.clone().build().is_ok() {
                builder = tmp;
            }
        } else {
            let rep = match key.rep_tag {
                1 => FuzzRepertoire::SinglePack(key.rep_val),
                2 => FuzzRepertoire::PackMask(key.rep_val),
                _ => FuzzRepertoire::Unrestricted,
            };
            builder = builder.repertoire(build_repertoire(rep));
        }
        match key.bom {
            1 => builder = builder.bom(BomMode::Text),
            2 => builder = builder.bom(BomMode::StripEncodedSignature),
            _ => {}
        }
        let units = [
            Unit::Bytes,
            Unit::Scalars,
            Unit::Utf16Units,
            Unit::Graphemes,
        ];
        for &(u_idx, min_o, max_o) in &key.limits {
            let unit = units[usize::from(u_idx)];
            let (min, max) = match (min_o, max_o) {
                (Some(a), Some(b)) => (Some(u64::from(a.min(b))), Some(u64::from(a.max(b)))),
                (Some(a), None) => (Some(u64::from(a)), None),
                (None, Some(b)) => (None, Some(u64::from(b))),
                (None, None) => (None, None),
            };
            builder = builder.limit(unit, LimitBounds { min, max });
        }
        builder.build().unwrap_or_else(|_| bank_get(0))
    }
}

#[derive(Clone, Copy, Debug, Arbitrary)]
pub enum FuzzEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl FuzzEncoding {
    pub const fn stream_encoding(self) -> StreamEncoding {
        match self {
            Self::Utf8 => StreamEncoding::Utf8,
            Self::Utf16Le => StreamEncoding::Utf16Le,
            Self::Utf16Be => StreamEncoding::Utf16Be,
        }
    }
}

/// Canonical comparison record, as `text-policy/src/admission/surface_parity.rs` keeps it but for
/// repair sources, which `assert_kept_repairs_match` compares.
#[derive(Debug, PartialEq, Eq)]
pub enum CanonicalRecord {
    Pass {
        output: Vec<u8>,
        counts: [u64; 4],
        repairs: Vec<(RuleId, u64)>,
        signature: Option<Range<usize>>,
    },
    Refuse {
        at: CheckPoint,
        total: u64,
        counts: Vec<(Subject, u64)>,
        witnesses: Vec<(Reason, Option<Range<u64>>)>,
        signature: Option<Range<usize>>,
    },
}

pub fn whole_record(admission: &Admission<'_>) -> CanonicalRecord {
    match admission {
        Admission::Pass(accepted) => {
            let counts = accepted.counts();
            let mut repairs: Vec<(RuleId, u64)> = Vec::new();
            for repair in accepted.repairs() {
                match repairs.last_mut() {
                    Some((rule, total)) if *rule == repair.rule() => *total += 1,
                    _ => repairs.push((repair.rule(), 1)),
                }
            }
            CanonicalRecord::Pass {
                output: accepted.as_str().as_bytes().to_vec(),
                counts: [
                    counts.bytes as u64,
                    counts.scalars as u64,
                    counts.utf16_units as u64,
                    counts.graphemes as u64,
                ],
                repairs,
                signature: accepted.ingress().consumed_signature(),
            }
        }
        Admission::Refuse(refused) => {
            let wide = |range: Range<usize>| range.start as u64..range.end as u64;
            let witnesses = refused
                .violations()
                .iter()
                .map(|violation| {
                    let bounds = match violation.location() {
                        Location::Exact(range) | Location::Covering(range) => Some(wide(range)),
                        Location::Disjoint(spans) => {
                            let spans: Vec<Range<usize>> = spans.iter().collect();
                            let ends = spans.first().zip(spans.last());
                            ends.map(|(first, last)| wide(first.start..last.end))
                        }
                        Location::WholeField => None,
                    };
                    (*violation.reason(), bounds)
                })
                .collect();
            CanonicalRecord::Refuse {
                at: refused.at(),
                total: refused.total(),
                counts: refused.counts().collect(),
                witnesses,
                signature: refused.ingress().consumed_signature(),
            }
        }
    }
}

pub fn stream_record(admission: &StreamAdmission, output: Vec<u8>) -> CanonicalRecord {
    match admission {
        StreamAdmission::Pass(accepted) => {
            let counts = accepted.counts();
            assert_eq!(accepted.output_bytes(), output.len() as u64);
            CanonicalRecord::Pass {
                output,
                counts: [
                    counts.bytes,
                    counts.scalars,
                    counts.utf16_units,
                    counts.graphemes,
                ],
                repairs: accepted
                    .repairs()
                    .iter()
                    .map(|pass| (pass.rule, pass.total))
                    .collect(),
                signature: accepted.ingress().consumed_signature(),
            }
        }
        StreamAdmission::Refuse(refused) => {
            let witnesses = refused
                .violations()
                .iter()
                .map(|violation| {
                    let bounds = match &violation.location {
                        StreamLocation::Exact(range) | StreamLocation::Covering(range) => {
                            Some(range.clone())
                        }
                        StreamLocation::Disjoint(ranges) => ranges
                            .first()
                            .zip(ranges.last())
                            .map(|(first, last)| first.start..last.end),
                        StreamLocation::WholeField | _ => None,
                    };
                    (violation.reason, bounds)
                })
                .collect();
            CanonicalRecord::Refuse {
                at: refused.at(),
                total: refused.total(),
                counts: refused.counts().collect(),
                witnesses,
                signature: refused.ingress().consumed_signature(),
            }
        }
    }
}

/// A pass's byte, scalar and UTF-16 counts are the accepted text's. Every admission path takes
/// them from the same ASCII span scanner, so only this checks the scanner's counts.
fn assert_counts_match(counts: [u64; 3], text: &[u8]) {
    let text = std::str::from_utf8(text).expect("accepted text is UTF-8");
    let expected = [
        text.len() as u64,
        text.chars().count() as u64,
        text.encode_utf16().count() as u64,
    ];
    assert_eq!(counts, expected, "counts of the accepted text");
}

/// [`assert_counts_match`] for a whole-text admission that passed.
pub fn assert_pass_counts(admission: &Result<Admission<'_>, OperationError>) {
    if let Ok(Admission::Pass(accepted)) = admission {
        let counts = accepted.counts();
        let counts = [counts.bytes, counts.scalars, counts.utf16_units].map(|n| n as u64);
        assert_counts_match(counts, accepted.as_str().as_bytes());
    }
}

/// [`assert_counts_match`] for a stream that passed with `output`.
pub fn assert_stream_pass_counts(accepted: &StreamAccepted, output: &[u8]) {
    let counts = accepted.counts();
    assert_counts_match([counts.bytes, counts.scalars, counts.utf16_units], output);
}

/// Each repair the stream kept has the replaced range and source bounds of the whole-text
/// ledger's repair in the same place among its rule's repairs. A truncated pass's last kept
/// repair may stop short of the ledger's, which joins the edits the stream could not keep.
pub fn assert_kept_repairs_match(stream: &StreamAccepted, whole: &Accepted<'_>) {
    let wide = |range: Range<usize>| range.start as u64..range.end as u64;
    for pass in stream.repairs() {
        let ledger = whole
            .repairs()
            .iter()
            .filter(|repair| repair.rule() == pass.rule)
            .map(|repair| {
                let source = match repair.source() {
                    Attribution::Exact(range) | Attribution::Covering(range) => range,
                    Attribution::Disjoint(spans) => spans.covering(),
                };
                (wide(repair.before()), wide(source))
            });
        let checked = pass.kept.len() - usize::from(pass.truncated && !pass.kept.is_empty());
        for (kept, expected) in pass.kept.iter().take(checked).zip(ledger) {
            let source = match &kept.source {
                StreamLocation::Exact(range) | StreamLocation::Covering(range) => range.clone(),
                other => panic!("{}: kept repair located {other:?}", pass.rule),
            };
            assert_eq!(
                (kept.before.clone(), source),
                expected,
                "{}: kept repair",
                pass.rule
            );
        }
    }
}

/// Split `bytes` into chunks using fuzzer-supplied cut specs (including empty chunks).
pub fn split_by_cuts<'a>(bytes: &'a [u8], cut_specs: &[u8]) -> Vec<&'a [u8]> {
    if cut_specs.is_empty() || bytes.is_empty() {
        return vec![bytes];
    }
    let len = bytes.len();
    let mut positions = Vec::with_capacity(cut_specs.len().min(32));
    let mut acc = 0usize;
    for &spec in cut_specs.iter().take(32) {
        if spec == 0 {
            positions.push(acc);
        } else {
            let step = usize::from(spec);
            acc = acc.saturating_add(step) % (len + 1);
            positions.push(acc);
        }
    }
    positions.sort_unstable();
    let mut chunks = Vec::with_capacity(positions.len() + 1);
    let mut start = 0usize;
    for pos in positions {
        chunks.push(&bytes[start..pos]);
        start = pos;
    }
    if start < len {
        chunks.push(&bytes[start..]);
    }
    chunks
}

/// Optionally splice boring ASCII/multilingual runs into bytes so skim paths trigger readily.
pub fn expand_with_runs(u: &mut Unstructured<'_>, bytes: Vec<u8>) -> Vec<u8> {
    let want_expand: bool = u.arbitrary().unwrap_or(false);
    if !want_expand {
        return bytes;
    }
    let run_kind: u8 = u.arbitrary().unwrap_or(0);
    let repeat: usize = usize::from(u.int_in_range(1u8..=4u8).unwrap_or(1));
    let run: &[u8] = match run_kind % 8 {
        0 => b"abcdefghijklmnopqrstuvwxyz ",
        1 => b"hello world foo bar baz ",
        2 => b"ab\ncd ef\ngh ij\nkl mn\nop",
        3 => b"0123456789 #* abcdefghij",
        4 => {
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442} \u{043C}\u{0438}\u{0440} ".as_bytes()
        }
        5 => "\u{0643}\u{062A}\u{0628} \u{0633}\u{0644}\u{0627}\u{0645} ".as_bytes(),
        6 => "\u{4E2D}\u{6587}\u{3042}\u{3044}\u{AC00}\u{AC01} ".as_bytes(),
        _ => b"                                ",
    };
    let pos: usize = usize::from(u.arbitrary::<u8>().unwrap_or(0)) % (bytes.len() + 1);
    let mut out = Vec::with_capacity(bytes.len() + run.len() * repeat);
    out.extend_from_slice(&bytes[..pos]);
    for _ in 0..repeat {
        out.extend_from_slice(run);
    }
    out.extend_from_slice(&bytes[pos..]);
    out
}

/// Build `Options` with either generous or tight caps to exercise error/capacity parity.
pub fn build_options(
    max_input: u64,
    tight: bool,
    out_cap: u8,
    stor_cap: u16,
    diag: bool,
) -> Options {
    if !tight {
        return Options::for_max_input(max_input.max(1024)).with_diagnostic(diag);
    }
    let output_bytes = u64::from(out_cap);
    let storage_bytes = u64::from(stor_cap) * 64;
    Options::for_max_input(max_input.max(64))
        .with_output_bytes(output_bytes)
        .with_storage_bytes(storage_bytes)
        .with_diagnostic(diag)
}
