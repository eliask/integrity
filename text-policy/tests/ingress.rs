//! Integration tests for strict UTF-8, UTF-16LE, UTF-16BE, and native UTF-16 ingress.
#![allow(clippy::panic, clippy::unwrap_used)]

use std::borrow::Cow;
use std::ops::Range;

use text_policy::{
    Action, Admission, BomMode, CheckPoint, Edition, EncodingErrorKind, Input, Location,
    OffsetUnit, OperationError, Options, Policy, PolicyBuilder, Reason, Repertoire, RuleId,
    SourceEncoding,
};

const OPTIONS: Options = Options::for_max_input(1_000_000);

/// Where an encoding failure is in the original input, and its kind.
type Failure = (Range<usize>, EncodingErrorKind);

/// A policy that accepts any valid text unchanged, handling a leading byte-order mark as `bom`.
fn accept_all(bom: BomMode) -> Policy {
    PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .bom(bom)
        .build()
        .unwrap()
}

/// The decoded text and the consumed signature of an input that ingress accepts.
fn decoded(
    input: Input<'_>,
    bom: BomMode,
    options: Options,
) -> (Cow<'_, str>, Option<Range<usize>>) {
    match accept_all(bom).admit(input, &options).unwrap() {
        Admission::Pass(accepted) => {
            assert!(accepted.repairs().is_empty(), "{input:?}");
            let signature = accepted.ingress().consumed_signature();
            (accepted.into_cow(), signature)
        }
        Admission::Refuse(refused) => panic!("expected a pass for {input:?}, got {refused:?}"),
    }
}

/// The one encoding failure ingress reports for an invalid input, and the consumed signature.
fn invalid(input: Input<'_>, bom: BomMode, options: Options) -> (Failure, Option<Range<usize>>) {
    match accept_all(bom).admit(input, &options).unwrap() {
        Admission::Refuse(refused) => {
            assert_eq!(refused.at(), CheckPoint::Ingress, "{input:?}");
            assert_eq!(refused.total(), 1, "{input:?}");
            let [violation] = refused.violations() else {
                panic!("expected one violation for {input:?}, got {refused:?}");
            };
            let (&Reason::InvalidEncoding(kind), Location::Exact(at)) =
                (violation.reason(), violation.location())
            else {
                panic!("expected an exact encoding failure for {input:?}, got {violation:?}");
            };
            ((at, kind), refused.ingress().consumed_signature())
        }
        Admission::Pass(accepted) => panic!("expected a refusal for {input:?}, got {accepted:?}"),
    }
}

#[test]
fn input_constructors_metadata_and_from_impls() {
    let raw_utf8 = b"hello";
    let str_in = "hello";
    let units = [0x0068u16, 0x0069];

    let i_utf8 = Input::utf8_bytes(raw_utf8);
    assert_eq!(i_utf8.encoding(), SourceEncoding::Utf8);
    assert_eq!(i_utf8.offset_unit(), OffsetUnit::Bytes);
    assert!(!i_utf8.is_empty());

    let i_str = Input::str(str_in);
    assert_eq!(i_str.encoding(), SourceEncoding::Utf8);
    assert_eq!(i_str.offset_unit(), OffsetUnit::Bytes);

    let i_le = Input::utf16_le_bytes(b"h\x00");
    assert_eq!(i_le.encoding(), SourceEncoding::Utf16Le);
    assert_eq!(i_le.offset_unit(), OffsetUnit::Bytes);

    let i_be = Input::utf16_be_bytes(b"\x00h");
    assert_eq!(i_be.encoding(), SourceEncoding::Utf16Be);
    assert_eq!(i_be.offset_unit(), OffsetUnit::Bytes);

    let i_units = Input::utf16_units(&units);
    assert_eq!(i_units.encoding(), SourceEncoding::Utf16Native);
    assert_eq!(i_units.offset_unit(), OffsetUnit::Utf16Units);

    assert_eq!(Input::from(str_in), Input::Str(str_in));
    assert_eq!(Input::from(raw_utf8.as_slice()), Input::Utf8Bytes(raw_utf8));
    assert_eq!(Input::from(raw_utf8), Input::Utf8Bytes(raw_utf8));
    assert_eq!(Input::from(units.as_slice()), Input::Utf16Units(&units));
    assert_eq!(Input::from(&units), Input::Utf16Units(&units));

    assert!(Input::utf8_bytes(b"").is_empty());
    assert!(Input::str("").is_empty());
    assert!(Input::utf16_le_bytes(b"").is_empty());
    assert!(Input::utf16_be_bytes(b"").is_empty());
    assert!(Input::utf16_units(&[]).is_empty());

    // An encoding failure gives its kind and where it is in the original input: here the high
    // surrogate between two letters.
    #[cfg(feature = "anatomy")]
    {
        use text_policy::inspection::{InspectionOutcome, InspectionRequest, inspect};
        let unpaired = [b'a', 0x00, 0x3D, 0xD8, b'b', 0x00];
        let request = InspectionRequest::new(Edition::U18_0_2026).unwrap();
        let InspectionOutcome::InvalidEncoding(failure, ingress) =
            inspect(Input::utf16_le_bytes(&unpaired), &request, &OPTIONS).unwrap()
        else {
            panic!("an unpaired surrogate is an encoding failure");
        };
        assert_eq!(failure.location(), 2..4);
        assert_eq!(failure.kind(), EncodingErrorKind::UnpairedHighSurrogate);
        assert_eq!(ingress.encoding(), SourceEncoding::Utf16Le);
        assert_eq!(ingress.offset_unit(), OffsetUnit::Bytes);
        assert_eq!(ingress.consumed_signature(), None);
    }
}

#[test]
fn decodes_all_five_variants_cleanly() {
    let strip = BomMode::StripEncodedSignature;

    // 1. Str (zero-copy borrowed)
    let s = "abc";
    let (text, signature) = decoded(Input::Str(s), strip, OPTIONS);
    assert!(matches!(text, Cow::Borrowed(t) if t.as_ptr() == s.as_ptr()));
    assert_eq!(signature, None);

    // 2. Utf8Bytes (zero-copy borrowed)
    let raw = b"abc";
    let (text, signature) = decoded(Input::Utf8Bytes(raw), strip, OPTIONS);
    assert!(matches!(text, Cow::Borrowed(t) if t.as_ptr() == raw.as_ptr()));
    assert_eq!(signature, None);

    // 3. Utf16LeBytes
    let le = [0xFF, 0xFE, b'a', 0x00, b'b', 0x00, b'c', 0x00];
    assert_eq!(
        decoded(Input::Utf16LeBytes(&le), strip, OPTIONS),
        (Cow::from("abc"), Some(0..2))
    );

    // 4. Utf16BeBytes
    let be = [0xFE, 0xFF, 0x00, b'a', 0x00, b'b', 0x00, b'c'];
    assert_eq!(
        decoded(Input::Utf16BeBytes(&be), strip, OPTIONS),
        (Cow::from("abc"), Some(0..2))
    );

    // 5. Utf16Units
    let units = [b'a' as u16, b'b' as u16, b'c' as u16];
    assert_eq!(
        decoded(Input::Utf16Units(&units), strip, OPTIONS),
        (Cow::from("abc"), None)
    );
}

#[test]
fn core1_malformed_utf16_examples() {
    let strip = BomMode::StripEncodedSignature;
    let failure = |start, end, kind| -> Failure { (start..end, kind) };

    // FF FE 61 00 62 -> signature [0, 2), error OddUtf16ByteLength [4, 5).
    let odd_le = [0xFF, 0xFE, 0x61, 0x00, 0x62];
    assert_eq!(
        invalid(Input::Utf16LeBytes(&odd_le), strip, OPTIONS),
        (
            failure(4, 5, EncodingErrorKind::OddUtf16ByteLength),
            Some(0..2)
        )
    );

    // Same bytes with BomMode::Text still fail at [4, 5), with no signature consumed.
    assert_eq!(
        invalid(Input::Utf16LeBytes(&odd_le), BomMode::Text, OPTIONS),
        (failure(4, 5, EncodingErrorKind::OddUtf16ByteLength), None)
    );

    // FE FF D8 00 DC -> signature [0, 2), error UnpairedHighSurrogate [2, 4).
    let unpaired_be = [0xFE, 0xFF, 0xD8, 0x00, 0xDC];
    assert_eq!(
        invalid(Input::Utf16BeBytes(&unpaired_be), strip, OPTIONS),
        (
            failure(2, 4, EncodingErrorKind::UnpairedHighSurrogate),
            Some(0..2)
        )
    );

    // Unpaired low surrogate comes first in source order.
    let unpaired_low = [0xDC, 0x00, 0xD8, 0x00];
    assert_eq!(
        invalid(Input::Utf16BeBytes(&unpaired_low), strip, OPTIONS),
        (failure(0, 2, EncodingErrorKind::UnpairedLowSurrogate), None)
    );

    // Native UTF-16 unpaired surrogates report unit spans [i, i + 1).
    for (units, expected) in [
        (
            &[0x0061, 0xD800, 0x0062][..],
            failure(1, 2, EncodingErrorKind::UnpairedHighSurrogate),
        ),
        (
            &[0xD800][..],
            failure(0, 1, EncodingErrorKind::UnpairedHighSurrogate),
        ),
        (
            &[0xDC00, 0xD800][..],
            failure(0, 1, EncodingErrorKind::UnpairedLowSurrogate),
        ),
    ] {
        assert_eq!(
            invalid(Input::Utf16Units(units), strip, OPTIONS),
            (expected, None)
        );
    }
}

#[test]
fn bom_swapped_double_and_text_preservation() {
    let strip = BomMode::StripEncodedSignature;
    let keep = BomMode::Text;
    let text = |input, bom| {
        let (text, signature) = decoded(input, bom, OPTIONS);
        (text.into_owned(), signature)
    };

    // Swapped BOM decodes as U+FFFE and is never stripped.
    assert_eq!(
        text(Input::Utf16LeBytes(&[0xFE, 0xFF, 0x61, 0x00]), strip),
        ("\u{FFFE}a".to_owned(), None)
    );
    assert_eq!(
        text(Input::Utf16BeBytes(&[0xFF, 0xFE, 0x00, 0x61]), strip),
        ("\u{FFFE}a".to_owned(), None)
    );

    // Double BOM: only the first signature is stripped; second is text.
    let double_le = [0xFF, 0xFE, 0xFF, 0xFE, 0x61, 0x00];
    assert_eq!(
        text(Input::Utf16LeBytes(&double_le), strip),
        ("\u{FEFF}a".to_owned(), Some(0..2))
    );
    let double_be = [0xFE, 0xFF, 0xFE, 0xFF, 0x00, 0x61];
    assert_eq!(
        text(Input::Utf16BeBytes(&double_be), strip),
        ("\u{FEFF}a".to_owned(), Some(0..2))
    );
    assert_eq!(
        text(Input::Utf8Bytes(b"\xEF\xBB\xBF\xEF\xBB\xBFa"), strip),
        ("\u{FEFF}a".to_owned(), Some(0..3))
    );

    // BomMode::Text preserves leading signature bytes as U+FEFF.
    assert_eq!(
        text(Input::Utf16LeBytes(&[0xFF, 0xFE, 0x61, 0x00]), keep),
        ("\u{FEFF}a".to_owned(), None)
    );
    assert_eq!(
        text(Input::Utf8Bytes(b"\xEF\xBB\xBFa"), keep),
        ("\u{FEFF}a".to_owned(), None)
    );

    // Str and Utf16Units ALWAYS treat U+FEFF as text, even under StripEncodedSignature.
    assert_eq!(
        text(Input::Str("\u{FEFF}a"), strip),
        ("\u{FEFF}a".to_owned(), None)
    );
    assert_eq!(
        text(Input::Utf16Units(&[0xFEFF, 0x0061]), strip),
        ("\u{FEFF}a".to_owned(), None)
    );
}

/// A signature directly before `#!` is never consumed, in any byte encoding: the system runs a
/// script with the interpreter it names only when its first bytes are `#!`, so the U+FEFF stays
/// text, which source@1 refuses. Anywhere else one signature is consumed and a second is text.
#[test]
fn a_signature_before_a_shebang_stays_text() {
    let strip = BomMode::StripEncodedSignature;
    for input in [
        Input::utf8_bytes(b"\xEF\xBB\xBF#!/bin/sh\n"),
        Input::utf16_le_bytes(b"\xFF\xFE#\0!\0/\0"),
        Input::utf16_be_bytes(b"\xFE\xFF\0#\0!\0/"),
    ] {
        let (text, signature) = decoded(input, strip, OPTIONS);
        assert!(text.starts_with("\u{FEFF}#!"), "{input:?}");
        assert_eq!(signature, None, "{input:?}");
    }
    for (input, len) in [
        (Input::utf8_bytes(b"\xEF\xBB\xBF# !"), 3),
        (Input::utf8_bytes(b"\xEF\xBB\xBF#"), 3),
        (Input::utf16_le_bytes(b"\xFF\xFE#\0"), 2),
        (Input::utf16_be_bytes(b"\xFE\xFF\0!\0#"), 2),
    ] {
        let (text, signature) = decoded(input, strip, OPTIONS);
        assert!(!text.starts_with('\u{FEFF}'), "{input:?}");
        assert_eq!(signature, Some(0..len), "{input:?}");
    }
    let (text, signature) = decoded(
        Input::utf8_bytes(b"\xEF\xBB\xBF\xEF\xBB\xBF#!"),
        strip,
        OPTIONS,
    );
    assert_eq!((text.as_ref(), signature), ("\u{FEFF}#!", Some(0..3)));
    let source = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(text_policy::PresetId::SOURCE_V1)
        .build()
        .unwrap();
    assert_eq!(source.bom(), strip);
    let Admission::Refuse(refused) = source
        .admit(Input::utf8_bytes(b"\xEF\xBB\xBF#!/bin/sh\n"), &OPTIONS)
        .unwrap()
    else {
        panic!("a signature before #! passed source@1");
    };
    assert_eq!(
        refused.violations().first().unwrap().reason(),
        &Reason::Rule {
            id: RuleId::INVISIBLES_V1,
            kind: text_policy::MatchKind::Scalar {
                scalar: '\u{FEFF}',
                classes: Edition::U18_0_2026.classes('\u{FEFF}'),
            },
        }
    );

    // Malformed inputs starting with a signature directly before `#!` also leave the signature
    // unconsumed, matching decoding; a malformed input with a signature not before `#!` still
    // consumes it.
    let failure = |start, end, kind| -> Failure { (start..end, kind) };
    for (input, expected) in [
        (
            Input::utf8_bytes(b"\xEF\xBB\xBF#!/bin/sh\n\xFF"),
            failure(13, 14, EncodingErrorKind::InvalidUtf8),
        ),
        (
            Input::utf16_le_bytes(b"\xFF\xFE#\x00!\x00\x00\xD8"),
            failure(6, 8, EncodingErrorKind::UnpairedHighSurrogate),
        ),
        (
            Input::utf16_le_bytes(b"\xFF\xFE#\x00!\x00\xFF"),
            failure(6, 7, EncodingErrorKind::OddUtf16ByteLength),
        ),
        (
            Input::utf16_be_bytes(b"\xFE\xFF\x00#\x00!\xD8\x00"),
            failure(6, 8, EncodingErrorKind::UnpairedHighSurrogate),
        ),
    ] {
        assert_eq!(
            invalid(input, strip, OPTIONS),
            (expected, None),
            "{input:?}"
        );
    }
    assert_eq!(
        invalid(Input::utf8_bytes(b"\xEF\xBB\xBF# \xFF"), strip, OPTIONS),
        (failure(5, 6, EncodingErrorKind::InvalidUtf8), Some(0..3))
    );

    // `transform::clean` uses the same invalid-encoding signature rule as `Policy::admit`.
    let recipe = text_policy::transform::Recipe::new(Edition::U18_0_2026, vec![]).unwrap();
    let Err(text_policy::transform::TransformError::InvalidEncoding(err, ingress)) =
        text_policy::transform::clean(
            &recipe,
            &source,
            Input::utf8_bytes(b"\xEF\xBB\xBF#!/bin/sh\n\xFF"),
            &OPTIONS,
        )
    else {
        panic!("expected InvalidEncoding from transform::clean");
    };
    assert_eq!(err.location(), 13..14);
    assert_eq!(ingress.consumed_signature(), None);
}

#[test]
fn supplementary_scalar_attributes_to_its_utf16_code_units() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .bom(BomMode::StripEncodedSignature)
        .action(RuleId::EMOJI_V1, Action::Reject)
        .build()
        .unwrap();
    let refusal_location = |input: Input<'_>| match profile.admit(input, &OPTIONS).unwrap() {
        Admission::Refuse(refused) => {
            assert_eq!(refused.at(), CheckPoint::Candidate);
            let [violation] = refused.violations() else {
                panic!("expected one violation, got {refused:?}");
            };
            assert!(matches!(
                violation.reason(),
                Reason::Rule {
                    id: RuleId::EMOJI_V1,
                    ..
                }
            ));
            let Location::Exact(at) = violation.location() else {
                panic!("expected an exact location, got {violation:?}");
            };
            at
        }
        Admission::Pass(accepted) => panic!("expected Refuse, got {accepted:?}"),
    };

    // UTF-16LE + BOM + "a\u{1F600}b":
    // [0, 2): BOM
    // [2, 4): 'a' -> decoded [0, 1)
    // [4, 8): U+1F600 (D83D DE00) -> decoded [1, 5)
    // [8, 10): 'b' -> decoded [5, 6)
    let le = [0xFF, 0xFE, b'a', 0x00, 0x3D, 0xD8, 0x00, 0xDE, b'b', 0x00];
    assert_eq!(refusal_location(Input::Utf16LeBytes(&le)), 4..8);

    // Native UTF-16: "a\u{1F600}b" -> [0x0061, 0xD83D, 0xDE00, 0x0062].
    let units = [0x0061, 0xD83D, 0xDE00, 0x0062];
    assert_eq!(refusal_location(Input::Utf16Units(&units)), 1..3);
}

#[test]
fn caps_give_errors_not_encoding_failures() {
    let strip = BomMode::StripEncodedSignature;
    let policy = accept_all(strip);
    let error = |input: Input<'_>, options: Options| policy.admit(input, &options).err();
    let too_large = |limit: u64, size: u64| {
        Some(OperationError::InputTooLarge {
            limit,
            size: Some(size),
        })
    };
    let failure = |start, end, kind| -> Failure { (start..end, kind) };

    // 1. A UTF-8 multibyte sequence or BOM longer than the input cap.
    let utf8_emoji = "\u{1F600}".as_bytes(); // 4 bytes
    for limit in 0..4 {
        assert_eq!(
            error(
                Input::Utf8Bytes(utf8_emoji),
                OPTIONS.with_input_bytes(limit)
            ),
            too_large(limit, 4)
        );
    }
    let utf8_bom_a = b"\xEF\xBB\xBFa";
    for limit in [1, 2, 3] {
        assert_eq!(
            error(
                Input::Utf8Bytes(utf8_bom_a),
                OPTIONS.with_input_bytes(limit)
            ),
            too_large(limit, 4)
        );
    }

    // Genuine EOF truncation IS InvalidUtf8.
    assert_eq!(
        invalid(Input::Utf8Bytes(b"a\xE2\x82"), strip, OPTIONS),
        (failure(1, 3, EncodingErrorKind::InvalidUtf8), None)
    );
    // Invalid byte following valid UTF-8 BOM shifts error span after [0, 3).
    assert_eq!(
        invalid(
            Input::Utf8Bytes(b"\xEF\xBB\xBF\xE2\x28\xA1"),
            strip,
            OPTIONS
        ),
        (failure(3, 4, EncodingErrorKind::InvalidUtf8), Some(0..3))
    );

    // 2. A UTF-16BE surrogate pair longer than the input cap.
    let be_emoji = [0xD8, 0x3D, 0xDE, 0x00];
    for limit in 0..4 {
        assert_eq!(
            error(
                Input::Utf16BeBytes(&be_emoji),
                OPTIONS.with_input_bytes(limit)
            ),
            too_large(limit, 4)
        );
    }

    // An input that ends in malformed UTF-16 is not decoded when it is over the input cap.
    let be_high_odd = [0xFE, 0xFF, 0xD8, 0x00, 0xDC];
    assert_eq!(
        error(
            Input::Utf16BeBytes(&be_high_odd),
            OPTIONS.with_input_bytes(4)
        ),
        too_large(4, 5)
    );
    // With input_bytes: 5 it reads the trailing byte and reports UnpairedHighSurrogate [2, 4).
    assert_eq!(
        invalid(
            Input::Utf16BeBytes(&be_high_odd),
            strip,
            OPTIONS.with_input_bytes(5)
        ),
        (
            failure(2, 4, EncodingErrorKind::UnpairedHighSurrogate),
            Some(0..2)
        )
    );

    // 3. Native UTF-16 counts two supplied bytes per unit, so an odd cap also refuses.
    let native_emoji = [0xD83Du16, 0xDE00];
    for limit in 0..4 {
        assert_eq!(
            error(
                Input::Utf16Units(&native_emoji),
                OPTIONS.with_input_bytes(limit)
            ),
            too_large(limit, 4)
        );
    }

    // 4. The output cap bounds UTF-16 transcoding, not zero-copy UTF-8/Str. Inspection produces
    // no text but the decoded one; admission also counts its accepted text against the cap.
    #[cfg(feature = "anatomy")]
    {
        use text_policy::Resource;
        use text_policy::inspection::{
            FeatureSelection, InspectionOutcome, InspectionRequest, inspect,
        };
        let request = InspectionRequest::new(Edition::U18_0_2026)
            .unwrap()
            .features(FeatureSelection::PROPERTIES);
        let complete = |input: Input<'_>, output: u64| {
            inspect(input, &request, &OPTIONS.with_output_bytes(output))
                .map(|outcome| matches!(outcome, InspectionOutcome::Complete(_)))
        };
        assert_eq!(
            complete(Input::Utf16Units(&[0x0061, 0x0062]), 1),
            Err(OperationError::Capacity {
                resource: Resource::Output,
                limit: 1,
            })
        );
        assert_eq!(complete(Input::Str("ab"), 0), Ok(true));
        assert_eq!(complete(Input::Utf8Bytes(b"ab"), 0), Ok(true));
    }
}

#[test]
fn empty_and_bom_only_inputs() {
    let strip = BomMode::StripEncodedSignature;
    let zero = Options::for_max_input(0);

    for input in [
        Input::Utf8Bytes(b""),
        Input::Str(""),
        Input::Utf16LeBytes(b""),
        Input::Utf16BeBytes(b""),
        Input::Utf16Units(&[]),
    ] {
        for bom in [strip, BomMode::Text] {
            assert_eq!(decoded(input, bom, zero), (Cow::from(""), None));
        }
    }

    // BOM-only with StripEncodedSignature (succeeds even with output_bytes = 0).
    let out_zero = OPTIONS.with_output_bytes(0);
    for (input, signature) in [
        (Input::Utf8Bytes(b"\xEF\xBB\xBF"), 0..3),
        (Input::Utf16LeBytes(b"\xFF\xFE"), 0..2),
        (Input::Utf16BeBytes(b"\xFE\xFF"), 0..2),
    ] {
        assert_eq!(
            decoded(input, strip, out_zero),
            (Cow::from(""), Some(signature))
        );
    }
}

#[test]
fn utf8_invalid_spans_match_maximal_subpart_after_single_pass_validation() {
    let strip = BomMode::StripEncodedSignature;
    let keep = BomMode::Text;
    let err = |start, end| -> Failure { (start..end, EncodingErrorKind::InvalidUtf8) };

    type Utf8Case<'a> = (&'a [u8], BomMode, Failure, Option<Range<usize>>);
    let cases: &[Utf8Case<'_>] = &[
        // Lone continuation and invalid starter bytes
        (b"\x80", keep, err(0, 1), None),
        (b"a\xFFb", keep, err(1, 2), None),
        // Overlong 2-, 3-, and 4-byte sequences
        (b"\xC0\xAF", keep, err(0, 1), None),
        (b"\xC1\xBF", keep, err(0, 1), None),
        (b"\xE0\x9F\x80", keep, err(0, 1), None),
        (b"\xF0\x8F\x80\x80", keep, err(0, 1), None),
        // UTF-16 surrogate encoded in UTF-8 and > U+10FFFF
        (b"\xED\xA0\x80", keep, err(0, 1), None),
        (b"\xF4\x90\x80\x80", keep, err(0, 1), None),
        // Truncated 2-, 3-, and 4-byte valid prefixes at EOF
        (b"x\xC2", keep, err(1, 2), None),
        (b"x\xE2\x82", keep, err(1, 3), None),
        (b"x\xF0\x9F\x98", keep, err(1, 4), None),
        // Valid prefix stopped by non-continuation byte
        (b"\xE2\x82x", keep, err(0, 2), None),
        (b"\xF0\x9F\x98x", keep, err(0, 3), None),
        // BOM followed by invalid byte: admission records the leading signature on invalid
        // encoding when the failure starts past it, except before `#!`, where the mark stays
        // text as it does on valid input.
        (b"\xEF\xBB\xBF\xFF", strip, err(3, 4), Some(0..3)),
        (b"\xEF\xBB\xBF\xFF", keep, err(3, 4), None),
        (b"\xEF\xBB\xBF#!\xFF", strip, err(5, 6), None),
        // Truncated BOM
        (b"\xEF\xBB", strip, err(0, 2), None),
    ];
    for (bytes, bom, expected_failure, expected_sig) in cases {
        assert_eq!(
            invalid(Input::Utf8Bytes(bytes), *bom, OPTIONS),
            (expected_failure.clone(), expected_sig.clone()),
            "{bytes:?}, {bom:?}"
        );
    }
}
