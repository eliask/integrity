//! Differential and chunk-invariance tests for `AdmitStream`.
//!
//! Verifies that `AdmitStream` agrees with `Policy::admit` across chunk boundaries, encodings,
//! presets, custom policies, BOM+`#!` splits, segmentation conflicts, NFC postconditions, and all
//! four non-constant fail-closed working-storage cases.
#![cfg(all(
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text",
    feature = "pack-arabic-script"
))]
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::fs;
use std::path::Path;

use text_policy::stream::{
    AdmitStream, StreamAdmission, StreamEncoding, StreamLocation, StreamOptions, StreamRefused,
};
use text_policy::{
    Action, Admission, BomMode, CheckPoint, Edition, Input, Location, OperationError, Options,
    PackId, PackSet, Policy, PolicyBuilder, PresetId, Repertoire, Resource, RuleId, Subject,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Summary {
    Pass {
        output: Vec<u8>,
        bytes: u64,
        scalars: u64,
        utf16_units: u64,
        graphemes: u64,
        sig: Option<(u64, u64)>,
        repair_total: u64,
    },
    Refuse {
        at: CheckPoint,
        total: u64,
        counts: Vec<(Subject, u64)>,
        sig: Option<(u64, u64)>,
    },
}

fn summarize_whole(admission: Admission<'_>) -> Summary {
    match admission {
        Admission::Pass(a) => {
            let c = a.counts();
            Summary::Pass {
                output: a.as_str().as_bytes().to_vec(),
                bytes: c.bytes as u64,
                scalars: c.scalars as u64,
                utf16_units: c.utf16_units as u64,
                graphemes: c.graphemes as u64,
                sig: a
                    .ingress()
                    .consumed_signature()
                    .map(|s| (s.start as u64, s.end as u64)),
                repair_total: a.repairs().len() as u64,
            }
        }
        Admission::Refuse(r) => Summary::Refuse {
            at: r.at(),
            total: r.total(),
            counts: r.counts().collect(),
            sig: r
                .ingress()
                .consumed_signature()
                .map(|s| (s.start as u64, s.end as u64)),
        },
    }
}

fn summarize_stream(admission: StreamAdmission, output: Vec<u8>) -> Summary {
    match admission {
        StreamAdmission::Pass(a) => {
            let c = a.counts();
            assert_eq!(a.output_bytes(), output.len() as u64);
            let repair_total: u64 = a.repairs().iter().map(|p| p.total).sum();
            Summary::Pass {
                output,
                bytes: c.bytes,
                scalars: c.scalars,
                utf16_units: c.utf16_units,
                graphemes: c.graphemes,
                sig: a
                    .ingress()
                    .consumed_signature()
                    .map(|s| (s.start as u64, s.end as u64)),
                repair_total,
            }
        }
        StreamAdmission::Refuse(r) => summarize_refused(&r),
    }
}

fn summarize_refused(r: &StreamRefused) -> Summary {
    Summary::Refuse {
        at: r.at(),
        total: r.total(),
        counts: r.counts().collect(),
        sig: r
            .ingress()
            .consumed_signature()
            .map(|s| (s.start as u64, s.end as u64)),
    }
}

fn assert_same_decision(label: &str, whole: &Summary, stream: &Summary) {
    match (whole, stream) {
        (
            Summary::Pass {
                output: wo,
                bytes: wb,
                scalars: ws,
                utf16_units: wu,
                graphemes: wg,
                sig: wsig,
                ..
            },
            Summary::Pass {
                output: so,
                bytes: sb,
                scalars: ss,
                utf16_units: su,
                graphemes: sg,
                sig: ssig,
                ..
            },
        ) => {
            assert_eq!(wo, so, "{label}: output bytes differ");
            assert_eq!(
                (wb, ws, wu, wg, wsig),
                (sb, ss, su, sg, ssig),
                "{label}: counts or consumed_signature differ"
            );
        }
        (
            Summary::Refuse {
                at: wa,
                total: wt,
                counts: wc,
                sig: wsig,
            },
            Summary::Refuse {
                at: sa,
                total: st,
                counts: sc,
                sig: ssig,
            },
        ) => {
            assert_eq!(
                (wa, wt, wc, wsig),
                (sa, st, sc, ssig),
                "{label}: refusal differs"
            );
        }
        _ => panic!("{label}: verdict mismatch: whole={whole:?}, stream={stream:?}"),
    }
}

fn run_stream(
    policy: &Policy,
    encoding: StreamEncoding,
    options: StreamOptions,
    chunks: &[&[u8]],
) -> Result<(StreamAdmission, Vec<u8>), OperationError> {
    let mut out = Vec::new();
    let mut cb = |text: &str| -> Result<(), OperationError> {
        out.extend_from_slice(text.as_bytes());
        Ok(())
    };
    let mut stream = AdmitStream::new(policy, encoding, options, &mut cb);
    for chunk in chunks {
        stream.feed(chunk)?;
    }
    let adm = stream.finish()?;
    Ok((adm, out))
}

fn split_fixed(bytes: &[u8], size: usize) -> Vec<&[u8]> {
    if bytes.is_empty() {
        return Vec::new();
    }
    bytes.chunks(size).collect()
}

fn split_lf(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            out.push(&bytes[start..=i]);
            start = i + 1;
        }
    }
    if start < bytes.len() {
        out.push(&bytes[start..]);
    }
    out
}

fn split_graphemes(bytes: &[u8]) -> Vec<&[u8]> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return split_fixed(bytes, 3);
    };
    let mut b = Edition::U18_0_2026.unicode().grapheme_boundaries();
    let mut out = Vec::new();
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        if b.starts_cluster(ch) && i > start {
            out.push(&bytes[start..i]);
            start = i;
        }
    }
    if start < bytes.len() {
        out.push(&bytes[start..]);
    }
    out
}

fn check_utf8_chunks(label: &str, policy: &Policy, bytes: &[u8]) {
    let whole_opts = Options::for_max_input((bytes.len().max(64) + 1024) as u64);
    let whole = summarize_whole(
        policy
            .admit(Input::utf8_bytes(bytes), &whole_opts)
            .expect("whole admit"),
    );
    let stream_opts = StreamOptions::new();

    let whole_chunks = if bytes.is_empty() {
        vec![]
    } else {
        vec![bytes]
    };
    let strategies: Vec<(&str, Vec<&[u8]>)> = vec![
        ("whole", whole_chunks),
        ("1B", split_fixed(bytes, 1)),
        ("7B", split_fixed(bytes, 7)),
        ("lf", split_lf(bytes)),
        ("grapheme", split_graphemes(bytes)),
        ("64KiB", split_fixed(bytes, 65_536)),
    ];
    let mut first_stream: Option<Summary> = None;
    for (name, chunks) in strategies {
        let (adm, out) =
            run_stream(policy, StreamEncoding::Utf8, stream_opts, &chunks).expect("stream");
        let summary = summarize_stream(adm, out);
        assert_same_decision(&format!("{label}/{name}"), &whole, &summary);
        if let Some(prev) = &first_stream {
            assert_eq!(prev, &summary, "{label}/{name}: chunk invariance broken");
        } else {
            first_stream = Some(summary);
        }
    }
}

fn encode_utf16_bytes(text: &str, be: bool, bom: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if bom {
        if be {
            out.extend_from_slice(&[0xFE, 0xFF]);
        } else {
            out.extend_from_slice(&[0xFF, 0xFE]);
        }
    }
    for u in text.encode_utf16() {
        if be {
            out.extend_from_slice(&u.to_be_bytes());
        } else {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }
    out
}

fn policies() -> Vec<(&'static str, Policy)> {
    let ed = Edition::U18_0_2026;
    let source = PolicyBuilder::new(ed)
        .preset(PresetId::SOURCE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("source");
    let prose = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("prose");
    let label = PolicyBuilder::new(ed)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("label");
    let prose_latin = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)))
        .build()
        .expect("prose_latin");
    let mut no_hidden = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted());
    no_hidden = no_hidden.refuse_hidden_deletions();
    let no_hidden = no_hidden.build().expect("no_hidden");
    let cond_delegation = PolicyBuilder::new(ed)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)))
        .action(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)
        .action(RuleId::OUTER_WHITESPACE_V1, Action::Repair)
        .build()
        .expect("cond_delegation");
    let explicit_add = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .repertoire(
            Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1))
                .with_scalar_range('\u{00B6}', '\u{00B6}')
                .expect("add scalars"),
        )
        .build()
        .expect("explicit_add");
    let mut all_reject_b = PolicyBuilder::new(ed).repertoire(Repertoire::unrestricted());
    let mut repair_only_b = PolicyBuilder::new(ed).repertoire(Repertoire::unrestricted());
    for &rule in RuleId::ALL {
        all_reject_b = all_reject_b.action(rule, Action::Reject);
        if rule.repair_impact().is_some() {
            repair_only_b = repair_only_b.action(rule, Action::Repair);
        }
    }
    vec![
        ("source@1", source),
        ("prose@1", prose),
        ("label@1", label),
        ("prose@1:latin-text@1", prose_latin),
        ("refuse_hidden_deletions", no_hidden),
        ("cond_delegation", cond_delegation),
        ("explicit_add", explicit_add),
        ("all_reject", all_reject_b.build().expect("all_reject")),
        ("repair_only", repair_only_b.build().expect("repair_only")),
    ]
}

#[test]
fn chunk_invariance_and_differential_across_policies() {
    // A lone CR that ends a 256-byte block of the stream's ASCII scan.
    let cr_after_block = [b"a".repeat(256), b"\rb".to_vec()].concat();
    let inputs: &[(&str, &[u8])] = &[
        ("empty", b""),
        ("ascii_clean", b"Hello, world!\nSecond line.\n"),
        ("crlf_and_cr", b"a\r\nb\rc\r\n\r"),
        ("bom_shebang", b"\xEF\xBB\xBF#! /bin/sh\necho ok\n"),
        ("bom_plain", b"\xEF\xBB\xBFHello\n"),
        ("bom_invalid", b"\xEF\xBB\xBF#!\xFF"),
        ("invalid_utf8", b"ok\xFFbad\xC0\x80end"),
        ("edge_ws", " \u{00A0}a\u{3000}\n b \t\n".as_bytes()),
        (
            "paste_debris",
            "a\u{200B}b\u{200C}\u{00AD}\u{2060}c\u{200E}d".as_bytes(),
        ),
        ("seg_line_end", "a \u{0301}\n".as_bytes()),
        ("seg_paste_debris", "e\u{200B}\u{0301}".as_bytes()),
        ("seg_prepend_nj", "\u{0600}\u{200C} ".as_bytes()),
        ("seg_outer_leading", " \u{0301}a".as_bytes()),
        ("seg_outer_trailing", "a\u{0600} ".as_bytes()),
        ("nfc_postcond", "a\u{0303}\u{200B}\u{0E01}".as_bytes()),
        (
            "nfd_latin",
            "caf\u{0065}\u{0301} \u{0061}\u{0300}\u{0316} \u{FB01}".as_bytes(),
        ),
        (
            "indic_joiners",
            "\u{0915}\u{094D}\u{200C}\u{0937} \u{0915}\u{094D} \u{0937}".as_bytes(),
        ),
        (
            "word_joiner_ctx",
            "\u{0600}\u{2060}\u{1F1EE}\r\u{1F600}".as_bytes(),
        ),
        ("explicit_pilcrow", "\u{00B6} test".as_bytes()),
        ("blank_controls", b"\x0B\x0B"),
        ("cr_after_block", &cr_after_block),
    ];
    for (pname, policy) in policies() {
        for (iname, bytes) in inputs {
            check_utf8_chunks(&format!("{pname}/{iname}"), &policy, bytes);
        }
    }
}

#[test]
fn utf16_odd_byte_splits_and_bom() {
    let ed = Edition::U18_0_2026;
    let prose = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("prose");
    let text = "Hello \u{00E9} \u{1F600}\r\n#!line\n";
    for (be, enc) in [
        (false, StreamEncoding::Utf16Le),
        (true, StreamEncoding::Utf16Be),
    ] {
        for bom in [false, true] {
            let bytes = encode_utf16_bytes(text, be, bom);
            let opts = StreamOptions::new();
            let (whole_adm, whole_out) =
                run_stream(&prose, enc, opts, &[&bytes]).expect("utf16 whole");
            let whole = summarize_stream(whole_adm, whole_out);
            for size in [1usize, 3, 5, 7] {
                let chunks = split_fixed(&bytes, size);
                let (adm, out) = run_stream(&prose, enc, opts, &chunks).expect("utf16 chunked");
                let got = summarize_stream(adm, out);
                assert_eq!(whole, got, "utf16 be={be} bom={bom} size={size} mismatch");
            }
        }
    }
}

#[test]
fn cross_64kib_nfc_boundary() {
    let prose = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("prose");
    let mut s = "a".repeat(65_536);
    s.push('\u{0301}');
    check_utf8_chunks("cross_64k_nfc", &prose, s.as_bytes());
}

#[test]
fn corpora_and_vector_prefixes() {
    let ed = Edition::U18_0_2026;
    let prose = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("prose");
    let label = PolicyBuilder::new(ed)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("label");

    // Bounded sample of attention-1.jsonl (first 128 lines, if present).
    let attn = Path::new("text-policy/spec/vectors/attention-1.jsonl");
    if let Ok(content) = fs::read_to_string(attn) {
        let joined: String = content.lines().take(128).collect::<Vec<_>>().join("\n");
        check_utf8_chunks("attention_128", &prose, joined.as_bytes());
    }

    // Bounded FLORES sample if available in container.
    let flores = Path::new("/corpora/flores-200");
    if flores.is_dir() {
        let mut buf = Vec::new();
        for name in [
            "eng_Latn.dev",
            "ara_Arab.dev",
            "deu_Latn.dev",
            "tha_Thai.dev",
        ] {
            let p = flores.join("dev").join(name);
            if let Ok(data) = fs::read(&p) {
                let take = data.len().min(8_192);
                let slice = &data[..take];
                if let Some(pos) = slice.iter().rposition(|&b| b == b'\n') {
                    buf.extend_from_slice(&slice[..=pos]);
                }
            }
        }
        if !buf.is_empty() {
            check_utf8_chunks("flores_prose", &prose, &buf);
            check_utf8_chunks("flores_label", &label, &buf);
        }
    }
}

#[test]
fn four_non_constant_repairs_fail_closed_under_storage_cap() {
    let ed = Edition::U18_0_2026;

    // 1. non-nfc@1 without mark refusal.
    let nfc_only = PolicyBuilder::new(ed)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .expect("nfc_only");
    let nfc_in = format!("a{}", "\u{0301}".repeat(512));
    let err = run_stream(
        &nfc_only,
        StreamEncoding::Utf8,
        StreamOptions::new().with_storage_bytes(64),
        &[nfc_in.as_bytes()],
    )
    .expect_err("non-nfc should fail closed");
    assert_eq!(
        err,
        OperationError::Capacity {
            resource: Resource::Storage,
            limit: 64
        }
    );

    // 2. Deferred paste-debris@1 non-joiner run.
    let debris_only = PolicyBuilder::new(ed)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .build()
        .expect("debris_only");
    let nj_in = format!(
        "\u{0915}\u{094D}\u{200D}\u{200C}{} ",
        "\u{2060}\u{200B}".repeat(256)
    );
    let err = run_stream(
        &debris_only,
        StreamEncoding::Utf8,
        StreamOptions::new().with_storage_bytes(64),
        &[nj_in.as_bytes()],
    )
    .expect_err("deferred non-joiner run should fail closed");
    assert_eq!(
        err,
        OperationError::Capacity {
            resource: Resource::Storage,
            limit: 64
        }
    );

    // 3. Heterogeneous line-end-whitespace@1 run.
    let le_only = PolicyBuilder::new(ed)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)
        .build()
        .expect("le_only");
    let ws_in = format!("a{}\n", " \t".repeat(256));
    let err = run_stream(
        &le_only,
        StreamEncoding::Utf8,
        StreamOptions::new().with_storage_bytes(64),
        &[ws_in.as_bytes()],
    )
    .expect_err("heterogeneous line-end ws should fail closed");
    assert_eq!(
        err,
        OperationError::Capacity {
            resource: Resource::Storage,
            limit: 64
        }
    );

    // 4. Heterogeneous outer-whitespace@1 run.
    let outer_only = PolicyBuilder::new(ed)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::OUTER_WHITESPACE_V1, Action::Repair)
        .build()
        .expect("outer_only");
    let outer_in = format!("a{}", " \t".repeat(256));
    let err = run_stream(
        &outer_only,
        StreamEncoding::Utf8,
        StreamOptions::new().with_storage_bytes(64),
        &[outer_in.as_bytes()],
    )
    .expect_err("heterogeneous outer ws should fail closed");
    assert_eq!(
        err,
        OperationError::Capacity {
            resource: Resource::Storage,
            limit: 64
        }
    );

    // storage_bytes = 0 fails closed on non-nfc repair.
    let err = run_stream(
        &nfc_only,
        StreamEncoding::Utf8,
        StreamOptions::new().with_storage_bytes(0),
        &[nfc_in.as_bytes()],
    )
    .expect_err("storage=0 should fail closed");
    assert_eq!(
        err,
        OperationError::Capacity {
            resource: Resource::Storage,
            limit: 0
        }
    );
}

#[test]
fn streaming_seg_check_matches_check_segmentation_edge_cases() {
    use text_policy::{ConflictCause, Location, Reason};

    let ed = Edition::U18_0_2026;
    let prose = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .build()
        .expect("build");
    let opts = Options::for_max_input(1024);
    let sopts = StreamOptions::new();

    // Helper: verify whole-text Policy::admit refuses at paste-debris@1 with exact locations and
    // edited scalars, and that AdmitStream agrees at 1-byte, 3-byte, and LF chunk splits.
    let check_case = |label: &str, input: &str, expected: &[(&[std::ops::Range<usize>], char)]| {
        let adm = prose.admit(Input::str(input), &opts).expect("whole admit");
        let Admission::Refuse(refused) = &adm else {
            panic!("{label}: expected refusal, got pass");
        };
        assert_eq!(
            refused.at(),
            CheckPoint::Repair(RuleId::PASTE_DEBRIS_V1),
            "{label}: wrong checkpoint"
        );
        let got: Vec<(Vec<std::ops::Range<usize>>, char)> = refused
            .findings(ed)
            .iter()
            .map(|f| {
                assert_eq!(
                    f.primary(),
                    Some(&Reason::RepairConflict {
                        id: RuleId::PASTE_DEBRIS_V1,
                        cause: ConflictCause::ChangesGraphemeSegmentation,
                    }),
                    "{label}: wrong reason"
                );
                let spans = match f.location() {
                    Location::Exact(r) => vec![r],
                    Location::Disjoint(sp) => sp.iter().collect(),
                    other => panic!("{label}: unexpected location {other:?}"),
                };
                let (ch, _) = f.edited().expect("edited metadata");
                (spans, ch)
            })
            .collect();
        let got_refs: Vec<(&[std::ops::Range<usize>], char)> =
            got.iter().map(|(s, c)| (s.as_slice(), *c)).collect();
        assert_eq!(got_refs.as_slice(), expected, "{label}: violations differ");

        let whole_summary = summarize_whole(adm);
        for (split_name, chunks) in [
            ("1b", split_fixed(input.as_bytes(), 1)),
            ("3b", split_fixed(input.as_bytes(), 3)),
            ("lf", split_lf(input.as_bytes())),
        ] {
            let (sadm, sout) =
                run_stream(&prose, StreamEncoding::Utf8, sopts, &chunks).expect("stream admit");
            assert_same_decision(
                &format!("{label}/{split_name}"),
                &whole_summary,
                &summarize_stream(sadm, sout),
            );
        }
    };

    // 1. Adjacent deletion U+200B U+200C before U+200D (si_Sinh.textproto / fill/distinct-common
    //    pattern): right edge of space must keep old_at_edge=true from U+200B, not overwrite with
    //    U+200C x U+200D = false.
    check_case(
        "adj_del_zwsp_zwnj_before_zwj",
        " \u{200B}\u{200C}\u{200D} ",
        &[(&[0..1, 7..10], '\u{200B}')],
    );

    // 2. Deleted extender U+200C after tab before U+200D (IdnaTest.txt pattern): left-edge
    //    split conflict at U+200D must NOT be suppressed by shortens_cluster.
    check_case(
        "tab_zwnj_zwj_left_edge",
        "\t\u{200C}\u{200D}.",
        &[(std::slice::from_ref(&(1..7)), '\u{200C}')],
    );

    // 3. Adjacent deletion U+200B U+200C after LF before U+200D U+200C U+0BC7
    //    (test_IAST_TamilGrantha_heart.txt pattern): before cluster starts at U+200C, not LF.
    check_case(
        "lf_zwsp_zwnj_zwj_vowel",
        "\n\u{200B}\u{200C}\u{200D}\u{200C}\u{0BC7}",
        &[(std::slice::from_ref(&(4..16)), '\u{200B}')],
    );

    // 4. Left-touching edit before an after-cluster conflict (het/joiners_3way pattern):
    //    edited scalar of the second conflict must be U+200C, not U+2060.
    let joiners = "\u{200C}\u{200D}\u{2060}".repeat(3);
    check_case(
        "joiners_3way_edited_scalar",
        &joiners,
        &[
            (std::slice::from_ref(&(0..6)), '\u{200C}'),
            (&[3..6, 9..15, 18..24], '\u{200C}'),
        ],
    );
}

/// The first violation's location from `AdmitStream` fed `bytes` in `chunk`-byte pieces, and
/// from `Policy::admit` in the same form.
fn utf16_locations(
    policy: &Policy,
    encoding: StreamEncoding,
    bytes: &[u8],
    chunk: usize,
) -> (StreamLocation, StreamLocation) {
    let input = match encoding {
        StreamEncoding::Utf16Le => Input::Utf16LeBytes(bytes),
        StreamEncoding::Utf16Be => Input::Utf16BeBytes(bytes),
        other => panic!("not UTF-16: {other:?}"),
    };
    let options = Options::for_max_input(bytes.len() as u64);
    let whole = match policy.admit(input, &options).expect("admit") {
        Admission::Refuse(refused) => {
            let wide = |range: std::ops::Range<usize>| range.start as u64..range.end as u64;
            match refused.violations()[0].location() {
                Location::Exact(range) => StreamLocation::Exact(wide(range)),
                Location::Covering(range) => StreamLocation::Covering(wide(range)),
                Location::Disjoint(spans) => {
                    StreamLocation::Disjoint(spans.iter().map(wide).collect())
                }
                Location::WholeField => StreamLocation::WholeField,
            }
        }
        Admission::Pass(_) => panic!("expected a refusal"),
    };
    let mut sink = |_: &str| -> Result<(), OperationError> { Ok(()) };
    let mut stream = AdmitStream::new(policy, encoding, StreamOptions::new(), &mut sink);
    for piece in bytes.chunks(chunk) {
        stream.feed(piece).expect("feed");
    }
    match stream.finish().expect("finish") {
        StreamAdmission::Refuse(refused) => (refused.violations()[0].location.clone(), whole),
        StreamAdmission::Pass(_) => panic!("expected a stream refusal"),
    }
}

/// `AdmitStream` locates a violation in a UTF-16 original in its bytes, as `Policy::admit` does.
/// It used to add the signature to decoded UTF-8 offsets, so U+200B after two letters came out
/// at `Covering(2..5)` instead of `Exact(4..6)`.
#[test]
fn utf16_stream_location_matches_original_byte_offsets() {
    let policy = |bom| {
        PolicyBuilder::new(Edition::U18_0_2026)
            .bom(bom)
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .build()
            .expect("policy builds")
    };
    let texts = [
        ("aa\u{200B}", BomMode::Text, 4..6),
        ("\u{1F600}\u{4E00}\u{E9}a\u{200B}", BomMode::Text, 10..12),
        (
            "\u{FEFF}\u{1F600}\u{200B}",
            BomMode::StripEncodedSignature,
            6..8,
        ),
        ("\u{FEFF}\u{1F600}\u{200B}", BomMode::Text, 0..2),
    ];
    for (text, bom, expected) in texts {
        let policy = policy(bom);
        let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for (encoding, bytes) in [(StreamEncoding::Utf16Le, le), (StreamEncoding::Utf16Be, be)] {
            for chunk in [1, 3, bytes.len()] {
                let (stream, whole) = utf16_locations(&policy, encoding, &bytes, chunk);
                let label = format!(
                    "{encoding:?} {} in {chunk}-byte chunks",
                    text.escape_unicode()
                );
                assert_eq!(whole, StreamLocation::Exact(expected.clone()), "{label}");
                assert_eq!(stream, whole, "{label}");
            }
        }
    }
}

/// A violation that starts further back than the stream keeps the UTF-16 correspondence for is
/// located by a range that holds it, never one that misses it: a line-end run of alternating
/// U+3000 and U+0020 fills a mixed segment every 32 scalars. Shorter, the run is exact.
#[test]
fn utf16_stream_location_covers_a_start_older_than_its_window() {
    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .action(RuleId::LINE_END_WHITESPACE_V1, Action::Reject)
        .build()
        .expect("policy builds");
    for (pairs, exact) in [(1_000, true), (8_000, false)] {
        let text = format!("a{}\n", "\u{3000} ".repeat(pairs));
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let (stream, whole) = utf16_locations(&policy, StreamEncoding::Utf16Le, &bytes, 4_096);
        let wide = 2..2 + 4 * pairs as u64;
        assert_eq!(whole, StreamLocation::Exact(wide.clone()), "{pairs} pairs");
        match stream {
            StreamLocation::Exact(got) => assert!(exact && got == wide, "{pairs}: {got:?}"),
            StreamLocation::Covering(got) => assert!(
                !exact && got.start <= wide.start && got.end == wide.end,
                "{pairs}: {got:?} does not hold {wide:?}"
            ),
            other => panic!("{pairs} pairs: {other:?}"),
        }
    }
}

/// Regression test: `AdmitStream` must keep coalescing adjacent repairs into the exact same pass
/// `total` even when `kept_repairs_cap` is 0 or after `truncated` becomes true.
#[test]
fn adjacent_repairs_keep_exact_total_when_kept_is_truncated() {
    let cases: &[(Policy, &str)] = &[
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .action(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)
                .build()
                .expect("policy builds"),
            "  \n",
        ),
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .action(RuleId::SOFT_HYPHENS_V1, Action::Repair)
                .build()
                .expect("policy builds"),
            "a\u{00AD}\u{00AD}b",
        ),
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .action(RuleId::SOFT_HYPHENS_V1, Action::Repair)
                .build()
                .expect("policy builds"),
            "a\u{00AD}b\u{00AD}\u{00AD}c\u{00AD}\u{00AD}\u{00AD}d",
        ),
    ];
    let opts = Options::for_max_input(128);
    for (policy, text) in cases {
        let mut whole_totals: Vec<(RuleId, u64)> = Vec::new();
        let whole = match policy.admit(Input::Str(text), &opts).expect("admit") {
            Admission::Pass(a) => a,
            Admission::Refuse(r) => panic!("expected pass for {text:?}, got {r:?}"),
        };
        for repair in whole.repairs() {
            match whole_totals.last_mut() {
                Some((rule, count)) if *rule == repair.rule() => *count += 1,
                _ => whole_totals.push((repair.rule(), 1)),
            }
        }
        for cap in [0usize, 1, 100] {
            let mut out = Vec::new();
            let mut sink = |chunk: &str| -> Result<(), OperationError> {
                out.extend_from_slice(chunk.as_bytes());
                Ok(())
            };
            let mut stream = AdmitStream::new(
                policy,
                StreamEncoding::Utf8,
                StreamOptions::new().with_kept_repairs_cap(cap),
                &mut sink,
            );
            stream.feed(text.as_bytes()).expect("feed");
            let accepted = match stream.finish().expect("finish") {
                StreamAdmission::Pass(a) => a,
                StreamAdmission::Refuse(r) => panic!("expected pass for {text:?}, got {r:?}"),
            };
            assert_eq!(out, whole.as_str().as_bytes(), "cap={cap} text={text:?}");
            let stream_totals: Vec<(RuleId, u64)> = accepted
                .repairs()
                .iter()
                .map(|p| (p.rule, p.total))
                .collect();
            assert_eq!(
                stream_totals, whole_totals,
                "cap={cap} text={text:?}: repair totals differ"
            );
            for pass in accepted.repairs() {
                assert!(
                    pass.kept.len() <= cap,
                    "cap={cap} text={text:?}: kept {} > cap",
                    pass.kept.len()
                );
            }
        }
    }
}

/// A field of 32 or more whitespace bytes refuses under `blank@1`. An ASCII chunk scanner that
/// counted any clean 32-byte chunk as non-blank let 32 spaces or line feeds pass, and 128 spaces
/// under a 111-byte output cap stop on the cap instead of refusing.
#[test]
fn blank_field_of_32_or_more_whitespace_bytes_refuses() {
    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .action(RuleId::BLANK_V1, Action::Reject)
        .build()
        .expect("policy builds");
    let spaces_32 = " ".repeat(32);
    let lfs_32 = "\n".repeat(32);
    let spaces_128 = " ".repeat(128);
    let cases = [
        ("32_spaces", spaces_32.as_str(), Options::for_max_input(64)),
        ("32_lfs", lfs_32.as_str(), Options::for_max_input(64)),
        (
            "128_spaces_tight_output",
            spaces_128.as_str(),
            Options::for_max_input(128).with_output_bytes(111),
        ),
    ];
    for (label, text, opts) in cases {
        match policy.admit(Input::Str(text), &opts) {
            Ok(Admission::Refuse(refused)) => {
                assert_eq!(refused.at(), CheckPoint::Candidate, "{label}");
                assert!(
                    refused
                        .counts()
                        .any(|(subject, _)| subject == Subject::Rule(RuleId::BLANK_V1)),
                    "{label}: {refused:?}"
                );
            }
            other => panic!("{label}: expected a blank@1 refusal, got {other:?}"),
        }
    }
}

/// Verify `StreamSink::record_repair` stays truncated once `MAX_KEPT_REPLACEMENT_BYTES` (4 KiB)
/// is exceeded while preserving exact repair `total` and accepted output bytes.
#[test]
fn stream_repair_truncates_cleanly_past_kept_replacement_cap() {
    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .action(RuleId::SPACE_VARIANTS_V1, Action::Repair)
        .build()
        .expect("policy builds");
    // Each U+00A0 is replaced by ' ' (1 byte); 4,200 separated occurrences exceed 4,096 kept bytes.
    let text = "\u{00A0}x".repeat(4_200);
    let mut out = Vec::new();
    let mut sink = |chunk: &str| -> Result<(), OperationError> {
        out.extend_from_slice(chunk.as_bytes());
        Ok(())
    };
    let mut stream = AdmitStream::new(
        &policy,
        StreamEncoding::Utf8,
        StreamOptions::new().with_kept_repairs_cap(10_000),
        &mut sink,
    );
    stream.feed(text.as_bytes()).expect("feed");
    let accepted = match stream.finish().expect("finish") {
        StreamAdmission::Pass(a) => a,
        StreamAdmission::Refuse(r) => panic!("expected pass, got {r:?}"),
    };
    assert_eq!(out, " x".repeat(4_200).as_bytes());
    let pass = &accepted.repairs()[0];
    assert_eq!(pass.rule, RuleId::SPACE_VARIANTS_V1);
    assert_eq!(pass.total, 4_200);
    assert!(pass.truncated);
    assert!(pass.kept.len() <= 4_096);
}
