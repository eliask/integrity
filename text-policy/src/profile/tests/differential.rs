#![allow(clippy::unwrap_used)]

use super::*;
use std::fs::File;
use std::io::{BufWriter, Write};

#[path = "../../../tests/support/preset_corpus.rs"]
mod preset_corpus;

const FULL: Budget = Budget::new()
    .with_input_bytes(262_144)
    .with_work(8_388_608)
    .with_findings(100)
    .with_output_bytes(262_144);

fn sweep(len: usize, mut run: impl FnMut(Budget) -> (usize, usize)) {
    let (spent, output) = run(FULL);
    for work in [
        0,
        1,
        2,
        3,
        4,
        7,
        8,
        15,
        16,
        31,
        32,
        63,
        64,
        127,
        128,
        255,
        256,
        511,
        512,
        1024,
        4096,
        65_536,
        spent.saturating_sub(1),
        spent,
        spent + 1,
    ] {
        run(FULL.with_work(work as u64));
    }
    let input_cap = len.saturating_sub(1);
    let output_cap = output.saturating_sub(1);
    for input_bytes in [0, 1, len / 2, input_cap, len] {
        run(FULL.with_input_bytes(input_bytes as u64));
    }
    for output_bytes in [0, 1, output / 2, output_cap, output] {
        run(FULL.with_output_bytes(output_bytes as u64));
    }
    run(FULL
        .with_work(spent.saturating_sub(1) as u64)
        .with_input_bytes(input_cap as u64)
        .with_output_bytes(output_cap as u64));
    run(Budget::new()
        .with_work(spent as u64)
        .with_input_bytes(len as u64)
        .with_output_bytes(output as u64)
        .with_findings(0));
}

// Use the same debug build and output format on both sides of a change.
#[test]
#[ignore = "writes a differential dump to TEXT_POLICY_DUMP"]
fn dump_profile_accounting() {
    let path = std::env::var_os("TEXT_POLICY_DUMP").unwrap();
    let mut dump = BufWriter::new(File::create(path).unwrap());
    let mut cases = 0;
    let mut rows = 0;
    writeln!(dump, "case\tbudget\tverdict\trefusal span\tconflict spans\twork remaining\treads\toutput\toutput context\tscanned bytes, UTF-8, completeness\tfindings, omitted\trepairs\tsource counts\toutput counts\tdestination count").unwrap();
    let mut profiles = Vec::new();
    for (alias, preset) in Profile::presets() {
        profiles.push((alias.to_owned(), Profile::named(preset.id).unwrap()));
    }
    let packs = [
        PackId::LATIN_V1,
        PackId::GREEK_LIMITED_V1,
        PackId::CYRILLIC_LIMITED_V1,
        PackId::CJK_LIMITED_V1,
    ];
    for field in ["prose@1", "label@1"] {
        for mask in 1..1 << packs.len() {
            let selected = PackSet::new(
                packs
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| mask & (1 << i) != 0)
                    .map(|(_, &pack)| pack),
            )
            .unwrap();
            let ids = selected
                .iter()
                .map(|pack| pack.as_str())
                .collect::<Vec<_>>()
                .join("+");
            profiles.push((
                format!("{field}/{ids}"),
                Profile::field(field, selected).unwrap(),
            ));
        }
    }
    for rule in Rule::ALL {
        let builder = Profile::builder();
        let builder = if rule == Rule::Repertoire {
            builder.repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED))
        } else {
            builder.reject(rule)
        };
        profiles.push((format!("reject/{}", rule.id()), builder.build().unwrap()));
        if rule.repairable() {
            profiles.push((
                format!("repair/{}", rule.id()),
                Profile::builder().repair(rule).build().unwrap(),
            ));
        }
    }
    profiles.extend([
        ("observe".into(), Profile::builder().build().unwrap()),
        (
            "reject/all".into(),
            Profile::builder()
                .repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED))
                .reject(&Rule::ALL)
                .build()
                .unwrap(),
        ),
        (
            "repair/all".into(),
            Rule::ALL
                .into_iter()
                .filter(|rule| rule.repairable())
                .fold(Profile::builder(), ProfileBuilder::repair)
                .build()
                .unwrap(),
        ),
        (
            "repair/debris-reject/non-nfc".into(),
            Profile::builder()
                .repair(Rule::PasteDebris)
                .reject(Rule::NonNfc)
                .build()
                .unwrap(),
        ),
        (
            "repair/cr-emoji-nfc-reject/bidi".into(),
            Profile::builder()
                .repair(Rule::Cr)
                .repair(Rule::Emoji)
                .repair(Rule::NonNfc)
                .reject(Rule::BidiControls)
                .build()
                .unwrap(),
        ),
    ]);

    let mut record = |profile: &Profile, profile_id: &str, name: &str, input: ProfileInput<'_>| {
        for count_output in [true, false] {
            cases += 1;
            let len = input.text.len() + input.mastodon_status().0.map_or(0, Warning::len);
            sweep(len, |budget| {
                let mut work = Work::new(budget.work());
                let mut output = String::new();
                let result = profile.run(input, &mut output, budget, &mut work, count_output);
                write!(dump, "{profile_id}/{name}/{count_output}\t{budget:?}\t").unwrap();
                rows += 1;
                let output_bytes = match result {
                    Ok((result, candidate)) => {
                        assert_eq!(result.work_remaining() as u64, work.remaining);
                        let text = candidate.text(&output);
                        let scan = &result.scan;
                        let context = result.output_context.or(result.refused_candidate_context);
                        writeln!(dump, "{:?}\t{:?}\t{:?}\t{}\t{}\t{text:?}\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}\t{:?}",
                            result.verdict, result.refusal_source, result.repair_conflict_sources,
                            work.remaining, work.reads, context,
                            (&scan.scanned, scan.utf8, scan.completeness),
                            (&scan.findings, scan.omitted_findings), result.repairs,
                            scan.counts, result.counts, result.destination_length,
                        ).unwrap();
                        let warning_bytes = match context {
                            Some(OutputContext::MastodonStatus {
                                warning: Some(warning),
                                ..
                            }) => warning.len(),
                            _ => 0,
                        };
                        text.map_or(0, str::len) + warning_bytes
                    }
                    Err(error) => {
                        writeln!(
                            dump,
                            "Err({error:?})\t{:?}\t{:?}\t{}\t{}\t-\t-\t-\t-\t-\t-\t-\t-",
                            work.refusal_source,
                            work.repair_conflict_sources,
                            work.remaining,
                            work.reads,
                        )
                        .unwrap();
                        0
                    }
                };
                (
                    usize::try_from(budget.work() - work.remaining).unwrap(),
                    output_bytes,
                )
            });
        }
    };
    let mut cross = |name: &str, input: &[u8]| {
        for (id, profile) in &profiles {
            record(profile, id, name, ProfileInput::new(input));
        }
    };
    preset_corpus::corpus(|_, input, _, name| {
        cross(name, input.text);
    });
    for (index, input) in super::tests::repair_inputs().iter().enumerate() {
        cross(&format!("repair-input-{index}"), input.as_bytes());
    }
    let inspector = [
        (
            "arabic",
            &include_bytes!("../../../tests/fixtures/inspector/arabic.input")[..],
        ),
        (
            "bidi",
            include_bytes!("../../../tests/fixtures/inspector/bidi.input"),
        ),
        (
            "compare-after",
            include_bytes!("../../../tests/fixtures/inspector/compare-after.input"),
        ),
        (
            "compare-before",
            include_bytes!("../../../tests/fixtures/inspector/compare-before.input"),
        ),
        (
            "invalid",
            include_bytes!("../../../tests/fixtures/inspector/invalid.input"),
        ),
        (
            "pdf",
            include_bytes!("../../../tests/fixtures/inspector/pdf.input"),
        ),
        (
            "show-body",
            include_bytes!("../../../tests/fixtures/inspector/show-body.input"),
        ),
        (
            "tags",
            include_bytes!("../../../tests/fixtures/inspector/tags.input"),
        ),
        (
            "title",
            include_bytes!("../../../tests/fixtures/inspector/title.input"),
        ),
    ];
    for (name, input) in inspector {
        cross(name, input);
    }
    for (name, input) in [
        ("empty", ""),
        (
            "combining",
            "Café cafe\u{301} α\u{0345}\u{0301} ϊ\u{0301} \u{0958}",
        ),
        ("line-breaks", "\t a\r\nb\rc\u{85}d\u{2028}  "),
        ("space-hyphen", " a\u{A0}\u{2002}b\u{2011}c\u{AD} "),
        ("styled", "𝐀 ① ² ℹ ™ ª º"),
        ("mixed", "Адрес aа café ώ \u{E000} \u{378} \u{10FFFF}"),
        ("joiners", "می\u{200C}خواهم क्\u{200D}ष"),
        ("emoji", "👩\u{200D}⚕\u{FE0E} 🇫😀🇮 8\u{FE0F}\u{20E3}"),
        ("debris-before-nfc", "\u{200B}e\u{301}"),
        (
            "flag-tags",
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
        ),
        ("hangul", "각 각 나"),
        (
            "cjk",
            "二〇二六年\u{3000}佐々木 山﨑 㶲分析 𠮟る カ\u{3099}",
        ),
    ] {
        cross(name, input.as_bytes());
    }
    for (name, input) in [
        ("long-marks", format!("a{}z", "\u{301}".repeat(8192))),
        (
            "hundred-thousand-marks",
            format!("a{}", "\u{301}".repeat(100_000)),
        ),
        ("leading-marks", "\u{315}\u{300}".repeat(256)),
        (
            "alternating-ccc",
            format!("a{}z", "\u{315}\u{300}".repeat(1024)),
        ),
        ("long-grapheme", format!("a{}", "\u{FE0F}".repeat(4096))),
    ] {
        cross(name, input.as_bytes());
    }
    cross(
        "malformed",
        b"e\xCC\x81\xF0\x9F\x92\xE2\x80\xAE\xFF\xC0\xAF\xED\xA0\x80\xF0",
    );
    preset_corpus::corpus(|profile, input, _, name| {
        if input.context.is_some() {
            let id = profile.preset.unwrap().info.id;
            record(profile, id, name, input);
        }
    });

    let repairs = Profile::builder()
        .repair(Rule::PasteDebris)
        .repair(Rule::NonNfc)
        .reject(Rule::BidiControls);
    let x = repairs
        .clone()
        .destination("x")
        .repair(Rule::SpaceVariants)
        .build()
        .unwrap();
    let nfc_then_refusal = "\u{00A0}\u{0315}\u{0300}\u{FFFE}";
    let result = x.apply(nfc_then_refusal, FULL).unwrap();
    assert!(matches!(result.verdict, Verdict::Refuse(_)));
    assert_eq!(result.output.as_deref(), Some(" \u{0300}\u{0315}\u{FFFE}"));
    record(&x, "custom-x", "nfc-then-refusal", nfc_then_refusal.into());

    let mastodon = repairs
        .clone()
        .destination("mastodon")
        .repair(Rule::Emoji)
        .limit(Unit::Bytes, 12)
        .build()
        .unwrap();
    for (name, body, warning, quote) in [
        (
            "repaired-warning",
            "body",
            "\u{00AD}e\u{301}😀".as_bytes(),
            false,
        ),
        (
            "promoted-warning",
            "",
            "\u{00AD}e\u{301}😀".as_bytes(),
            false,
        ),
        ("quoted-warning", "", "\u{00AD}e\u{301}😀".as_bytes(), true),
        (
            "warning-rule-refusal",
            "body",
            "😀e\u{202E}".as_bytes(),
            true,
        ),
        ("invalid-warning", "e\u{301}", &b"cw\xFF"[..], false),
        ("cut-warning", "body", &b"cw\xE2\x80"[..], true),
    ] {
        let input =
            ProfileInput::from(body).with_context(Context::MastodonStatusBytes { warning, quote });
        record(&mastodon, "custom-mastodon", name, input);
    }
    let bluesky = repairs
        .clone()
        .destination("bluesky")
        .repair(Rule::Emoji)
        .build()
        .unwrap();
    let facets = [7..10, 11..15];
    let input =
        ProfileInput::from("😀e\u{301}sky blue").with_context(Context::BlueskyFacets(&facets));
    record(&bluesky, "custom-bluesky", "remapped-facets", input);

    let youtube = repairs
        .destination("youtube-tags")
        .repair(Rule::Emoji)
        .limit(Unit::Bytes, 12)
        .build()
        .unwrap();
    let tags = [0..7, 7..11];
    let input =
        ProfileInput::from("😀e\u{301}a\u{301}b").with_context(Context::YouTubeTagRanges(&tags));
    record(&youtube, "custom-youtube-tags", "repaired-tags", input);

    // Include every qualification status, including bare unqualified entries.
    let emoji_spellings: Vec<String> =
        include_str!("../../../../bounded-unicode/tools/ucd-18.0.0/emoji-test.txt")
            .lines()
            .filter_map(|line| {
                line.split('#')
                    .next()?
                    .split_once(';')
                    .map(|(scalars, _)| scalars)
            })
            .map(|scalars| {
                scalars
                    .split_ascii_whitespace()
                    .map(|cp| char::from_u32(u32::from_str_radix(cp, 16).unwrap()).unwrap())
                    .collect()
            })
            .collect();
    let emoji_spellings = emoji_spellings.join(".");
    for rule in [Rule::Emoji, Rule::Repertoire] {
        let profile = if rule == Rule::Emoji {
            Profile::builder().repair(rule)
        } else {
            Profile::builder().repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        }
        .build()
        .unwrap();
        record(
            &profile,
            rule.id(),
            "emoji-test-spellings",
            emoji_spellings.as_str().into(),
        );
    }

    let (standalone_cases, standalone_rows) = dump_standalone(&mut dump);
    dump.flush().unwrap();
    println!("{cases} profile/input/mode cases, {rows} rows");
    println!("{standalone_cases} standalone cases, {standalone_rows} rows");
    println!(
        "{} cases, {} rows total",
        cases + standalone_cases,
        rows + standalone_rows
    );
}

fn dump_standalone(dump: &mut impl Write) -> (usize, usize) {
    writeln!(dump, "case\tbudget\tverdict or error\trefusal span\twork remaining\treads\tscanned bytes, UTF-8, completeness\tfindings, omitted\tcounts").unwrap();
    let mut cases = 0;
    let mut rows = 0;
    for (name, input) in [
        ("empty", &b""[..]),
        (
            "emoji-prefix",
            "© ©\u{FE0E} ©\u{FE0F} 👩\u{200D}⚕\u{FE0F}x".as_bytes(),
        ),
        ("nfc-prefix", "e\u{301}a\u{315}\u{300}z".as_bytes()),
        (
            "tag-prefix",
            "🏴\u{E0075}\u{E0073}\u{E0063}\u{E0061}\u{E007F}x".as_bytes(),
        ),
        ("malformed", &b"a\xCC\x81\xFF\xF0\x9F\x92"[..]),
    ] {
        for (mode, rules) in [("inspect", None), ("scan-nfc", Some(Rule::NonNfc.into()))] {
            cases += 1;
            let mut run = |budget: Budget| {
                let mut work = Work::new(budget.work());
                let mut findings = scan::Findings::new(budget.findings(), false);
                let mut meter = Meter::default();
                let (mut scan, _) = scan::source(
                    input,
                    usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX),
                    &mut work,
                    &mut findings,
                    &mut meter,
                    rules,
                )
                .unwrap();
                findings.finish(&mut scan);
                if rules.is_none() {
                    // Inspect exposes remaining work. Read counts live in the scanner.
                    let report = crate::inspect(input, budget).unwrap();
                    assert_eq!(report.scan, scan);
                    assert_eq!(report.malformed_source(), work.refusal_source.as_ref());
                    assert_eq!(report.work_remaining() as u64, work.remaining);
                }
                writeln!(
                    dump,
                    "{mode}/{name}\t{budget:?}\t{:?}\t{:?}\t{}\t{}\t{:?}\t{:?}\t{:?}",
                    work.decision,
                    work.refusal_source,
                    work.remaining,
                    work.reads,
                    (&scan.scanned, scan.utf8, scan.completeness),
                    (&scan.findings, scan.omitted_findings),
                    scan.counts,
                )
                .unwrap();
                rows += 1;
                (usize::try_from(budget.work() - work.remaining).unwrap(), 0)
            };
            sweep(input.len(), &mut run);
            for input_bytes in 0..input.len() {
                run(FULL.with_input_bytes(input_bytes as u64));
            }
        }
        if let Ok(input) = std::str::from_utf8(input) {
            cases += 1;
            let mut run = |budget: Budget| {
                let measured = crate::measure(input, budget);
                let mut work = Work::new(budget.work());
                let mut meter = Meter::default();
                // Replay the public call's metering to expose its work and reads.
                let counted = crate::require(
                    input.len(),
                    usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX),
                    Resource::InputBytes,
                )
                .and_then(|()| meter.run(input, &mut work))
                .map(|()| meter.counts);
                assert_eq!(
                    measured.as_ref().map_err(ToString::to_string),
                    counted.as_ref().map_err(ToString::to_string)
                );
                let status = measured.as_ref().map(|_| ());
                writeln!(
                    dump,
                    "measure/{name}\t{budget:?}\t{status:?}\t-\t{}\t{}\t-\t-\t{:?}",
                    work.remaining,
                    work.reads,
                    measured.as_ref().ok()
                )
                .unwrap();
                rows += 1;
                (usize::try_from(budget.work() - work.remaining).unwrap(), 0)
            };
            sweep(input.len(), &mut run);
            for input_bytes in 0..input.len() {
                run(FULL.with_input_bytes(input_bytes as u64));
            }
        }
    }
    (cases, rows)
}
