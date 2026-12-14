//! Integration tests for strict metered UTF-8, UTF-16LE, UTF-16BE, and native UTF-16 ingress.
#![allow(clippy::panic, clippy::unwrap_used)]

use std::borrow::Cow;

use bounded_unicode::Accounting;
use text_policy::{
    Affinity, Anchor, Attribution, Budget, DecodedIngress, EditMap, EditPass, EncodingErrorKind,
    EncodingFailure, IngressConfig, IngressDecode, Input, Offset, OffsetUnit, ProjectedSpan,
    Resource, RuleId, SourceEncoding, SourceId, SourceInfo, SourceStage, Span, decode_ingress,
    decode_ingress_with_accounting,
};

const ORIG: SourceId = SourceId::new(1);
const DEC: SourceId = SourceId::new(2);
const OUT: SourceId = SourceId::new(3);

fn full_budget() -> Budget {
    Budget {
        input_bytes: 1_000_000,
        work: 1_000_000,
        findings: 1_000,
        output_bytes: 1_000_000,
    }
}

fn span(source: SourceId, start: Offset, end: Offset) -> Span {
    Span::new(source, start, end).unwrap()
}

fn out_info() -> SourceInfo {
    SourceInfo::new(
        OUT,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    )
}

#[derive(Debug)]
struct TestAccounting {
    remaining: usize,
    charged: usize,
    reads: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Exhausted;

impl TestAccounting {
    fn new(limit: usize) -> Self {
        Self {
            remaining: limit,
            charged: 0,
            reads: 0,
        }
    }
}

impl Accounting for TestAccounting {
    type Error = Exhausted;

    fn charge(&mut self, steps: usize) -> Result<(), Self::Error> {
        self.remaining = self.remaining.checked_sub(steps).ok_or(Exhausted)?;
        self.charged += steps;
        Ok(())
    }

    fn record_reads(&mut self, units: usize) {
        self.reads += units;
    }

    fn next_char_index(
        &mut self,
        chars: &mut std::str::CharIndices<'_>,
    ) -> Result<Option<(usize, char)>, Self::Error> {
        if chars.as_str().is_empty() {
            return Ok(None);
        }
        self.charge(1)?;
        let next = chars.next();
        self.record_reads(next.map_or(0, |(_, ch)| ch.len_utf8()));
        Ok(next)
    }

    fn next_entry<'a, T>(
        &mut self,
        entries: &mut std::slice::Iter<'a, T>,
    ) -> Result<Option<&'a T>, Self::Error> {
        if entries.as_slice().is_empty() {
            return Ok(None);
        }
        self.charge(1)?;
        let next = entries.next();
        self.record_reads(usize::from(next.is_some()));
        Ok(next)
    }
}

fn unwrap_decoded(res: IngressDecode<'_>) -> DecodedIngress<'_> {
    match res {
        IngressDecode::Decoded(decoded) => decoded,
        other => panic!("expected Decoded, got {other:?}"),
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

    let failure = EncodingFailure::new(span(ORIG, 2, 4), EncodingErrorKind::UnpairedHighSurrogate);
    assert_eq!(failure.span(), span(ORIG, 2, 4));
    assert_eq!(failure.kind(), EncodingErrorKind::UnpairedHighSurrogate);
}

#[test]
fn decodes_all_five_variants_cleanly() {
    let strip = IngressConfig::strip_encoded_signature();

    // 1. Str (zero-copy borrowed)
    let s = "abc";
    let d_str = unwrap_decoded(decode_ingress(
        Input::Str(s),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    let (d_str_text, _, d_str_sig) = d_str.into_parts();
    assert!(matches!(d_str_text, Cow::Borrowed(_)));
    assert_eq!(d_str_text.as_ptr(), s.as_ptr());
    assert_eq!(d_str_sig, None);

    // 2. Utf8Bytes (zero-copy borrowed)
    let raw = b"abc";
    let d_u8 = unwrap_decoded(decode_ingress(
        Input::Utf8Bytes(raw),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    let (d_u8_text, _, d_u8_sig) = d_u8.into_parts();
    assert!(matches!(d_u8_text, Cow::Borrowed(_)));
    assert_eq!(d_u8_text.as_ptr(), raw.as_ptr());
    assert_eq!(d_u8_sig, None);

    // 3. Utf16LeBytes
    let le = [0xFF, 0xFE, b'a', 0x00, b'b', 0x00, b'c', 0x00];
    let d_le = unwrap_decoded(decode_ingress(
        Input::Utf16LeBytes(&le),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_le.text(), "abc");
    assert_eq!(d_le.consumed_signature(), Some(span(ORIG, 0, 2)));

    // 4. Utf16BeBytes
    let be = [0xFE, 0xFF, 0x00, b'a', 0x00, b'b', 0x00, b'c'];
    let d_be = unwrap_decoded(decode_ingress(
        Input::Utf16BeBytes(&be),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_be.text(), "abc");
    assert_eq!(d_be.consumed_signature(), Some(span(ORIG, 0, 2)));

    // 5. Utf16Units
    let units = [b'a' as u16, b'b' as u16, b'c' as u16];
    let d_units = unwrap_decoded(decode_ingress(
        Input::Utf16Units(&units),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_units.text(), "abc");
    assert_eq!(d_units.consumed_signature(), None);
}

#[test]
fn core1_malformed_utf16_examples() {
    let strip = IngressConfig::strip_encoded_signature();

    // FF FE 61 00 62 -> signature [0, 2), error OddUtf16ByteLength [4, 5).
    let odd_le = [0xFF, 0xFE, 0x61, 0x00, 0x62];
    assert_eq!(
        decode_ingress(
            Input::Utf16LeBytes(&odd_le),
            strip,
            ORIG,
            DEC,
            full_budget()
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 4, 5),
            EncodingErrorKind::OddUtf16ByteLength,
        ))
    );

    // Same bytes with BomMode::Text still fail at [4, 5).
    assert_eq!(
        decode_ingress(
            Input::Utf16LeBytes(&odd_le),
            IngressConfig::strict_text(),
            ORIG,
            DEC,
            full_budget(),
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 4, 5),
            EncodingErrorKind::OddUtf16ByteLength,
        ))
    );

    // FE FF D8 00 DC -> signature [0, 2), error UnpairedHighSurrogate [2, 4).
    let unpaired_be = [0xFE, 0xFF, 0xD8, 0x00, 0xDC];
    assert_eq!(
        decode_ingress(
            Input::Utf16BeBytes(&unpaired_be),
            strip,
            ORIG,
            DEC,
            full_budget()
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 2, 4),
            EncodingErrorKind::UnpairedHighSurrogate,
        ))
    );

    // Unpaired low surrogate comes first in source order.
    let unpaired_low = [0xDC, 0x00, 0xD8, 0x00];
    assert_eq!(
        decode_ingress(
            Input::Utf16BeBytes(&unpaired_low),
            strip,
            ORIG,
            DEC,
            full_budget(),
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 0, 2),
            EncodingErrorKind::UnpairedLowSurrogate,
        ))
    );

    // Native UTF-16 unpaired surrogates report unit spans [i, i + 1).
    assert_eq!(
        decode_ingress(
            Input::Utf16Units(&[0x0061, 0xD800, 0x0062]),
            strip,
            ORIG,
            DEC,
            full_budget(),
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 1, 2),
            EncodingErrorKind::UnpairedHighSurrogate,
        ))
    );
    assert_eq!(
        decode_ingress(
            Input::Utf16Units(&[0xD800]),
            strip,
            ORIG,
            DEC,
            full_budget(),
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 0, 1),
            EncodingErrorKind::UnpairedHighSurrogate,
        ))
    );
    assert_eq!(
        decode_ingress(
            Input::Utf16Units(&[0xDC00, 0xD800]),
            strip,
            ORIG,
            DEC,
            full_budget(),
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 0, 1),
            EncodingErrorKind::UnpairedLowSurrogate,
        ))
    );
}

#[test]
fn core1_nfd_attribution_and_nfc_edit_map_composition() {
    let strip = IngressConfig::strip_encoded_signature();

    // UTF-8: "e\u{0301}" -> original [0, 3) bytes.
    let utf8_decoded = unwrap_decoded(decode_ingress(
        Input::Utf8Bytes("e\u{0301}".as_bytes()),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    let (utf8_text, utf8_map, _) = utf8_decoded.into_parts();
    let mut map_utf8 = EditMap::with_ingress(utf8_map, out_info()).unwrap();
    let (nfc_pass, nfc_out) =
        EditPass::from_replacements(RuleId::NON_NFC_V1, &utf8_text, &[(0..3, "\u{00E9}")]).unwrap();
    assert_eq!(nfc_out, "\u{00E9}");
    assert!(map_utf8.push_pass(nfc_pass.clone()));
    assert_eq!(
        map_utf8.attribute_decoded_range(0, 3),
        Attribution::Exact(span(ORIG, 0, 3))
    );
    assert_eq!(
        map_utf8.attribute_output_range(0, 2),
        Attribution::Exact(span(ORIG, 0, 3))
    );

    // UTF-8 with BOM: EF BB BF + "e\u{0301}" -> signature [0, 3), original [3, 6) bytes.
    let utf8_bom = [0xEF, 0xBB, 0xBF, b'e', 0xCC, 0x81];
    let utf8_bom_decoded = unwrap_decoded(decode_ingress(
        Input::Utf8Bytes(&utf8_bom),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(
        utf8_bom_decoded.consumed_signature(),
        Some(span(ORIG, 0, 3))
    );
    let (_, utf8_bom_map, _) = utf8_bom_decoded.into_parts();
    let mut map_utf8_bom = EditMap::with_ingress(utf8_bom_map, out_info()).unwrap();
    assert!(map_utf8_bom.push_pass(nfc_pass.clone()));
    assert_eq!(
        map_utf8_bom.attribute_decoded_range(0, 3),
        Attribution::Exact(span(ORIG, 3, 6))
    );
    assert_eq!(
        map_utf8_bom.attribute_output_range(0, 2),
        Attribution::Exact(span(ORIG, 3, 6))
    );
    let mut acc = TestAccounting::new(100);
    assert_eq!(
        map_utf8_bom
            .project_span(span(ORIG, 0, 3), &mut acc)
            .unwrap(),
        ProjectedSpan::Deleted(Anchor::new(OUT, 0, Affinity::Left))
    );
    assert_eq!(
        map_utf8_bom
            .project_span(span(ORIG, 3, 6), &mut acc)
            .unwrap(),
        ProjectedSpan::Exact(span(OUT, 0, 2))
    );

    // Native UTF-16: [0x0065, 0x0301] -> original [0, 2) units.
    let native_decoded = unwrap_decoded(decode_ingress(
        Input::Utf16Units(&[0x0065, 0x0301]),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    let (_, native_map, _) = native_decoded.into_parts();
    let mut map_native = EditMap::with_ingress(native_map, out_info()).unwrap();
    assert!(map_native.push_pass(nfc_pass.clone()));
    assert_eq!(
        map_native.attribute_decoded_range(0, 3),
        Attribution::Exact(span(ORIG, 0, 2))
    );
    assert_eq!(
        map_native.attribute_output_range(0, 2),
        Attribution::Exact(span(ORIG, 0, 2))
    );

    // UTF-16LE with BOM: FF FE 65 00 01 03 -> signature [0, 2), original [2, 6) bytes.
    let le_bom = [0xFF, 0xFE, 0x65, 0x00, 0x01, 0x03];
    let le_decoded = unwrap_decoded(decode_ingress(
        Input::Utf16LeBytes(&le_bom),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(le_decoded.consumed_signature(), Some(span(ORIG, 0, 2)));
    let (_, le_map, _) = le_decoded.into_parts();
    let mut map_le = EditMap::with_ingress(le_map, out_info()).unwrap();
    assert!(map_le.push_pass(nfc_pass));
    assert_eq!(
        map_le.attribute_decoded_range(0, 3),
        Attribution::Exact(span(ORIG, 2, 6))
    );
    assert_eq!(
        map_le.attribute_output_range(0, 2),
        Attribution::Exact(span(ORIG, 2, 6))
    );
}

#[test]
fn bom_swapped_double_and_text_preservation() {
    let strip = IngressConfig::strip_encoded_signature();
    let keep = IngressConfig::strict_text();

    // Swapped BOM decodes as U+FFFE and is never stripped.
    let le_swapped = [0xFE, 0xFF, 0x61, 0x00];
    let d_le_swapped = unwrap_decoded(decode_ingress(
        Input::Utf16LeBytes(&le_swapped),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_le_swapped.text(), "\u{FFFE}a");
    assert_eq!(d_le_swapped.consumed_signature(), None);

    let be_swapped = [0xFF, 0xFE, 0x00, 0x61];
    let d_be_swapped = unwrap_decoded(decode_ingress(
        Input::Utf16BeBytes(&be_swapped),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_be_swapped.text(), "\u{FFFE}a");
    assert_eq!(d_be_swapped.consumed_signature(), None);

    // Double BOM: only the first signature is stripped; second is text.
    let double_le = [0xFF, 0xFE, 0xFF, 0xFE, 0x61, 0x00];
    let d_double_le = unwrap_decoded(decode_ingress(
        Input::Utf16LeBytes(&double_le),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_double_le.text(), "\u{FEFF}a");
    assert_eq!(d_double_le.consumed_signature(), Some(span(ORIG, 0, 2)));

    let double_be = [0xFE, 0xFF, 0xFE, 0xFF, 0x00, 0x61];
    let d_double_be = unwrap_decoded(decode_ingress(
        Input::Utf16BeBytes(&double_be),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_double_be.text(), "\u{FEFF}a");
    assert_eq!(d_double_be.consumed_signature(), Some(span(ORIG, 0, 2)));

    let double_utf8 = b"\xEF\xBB\xBF\xEF\xBB\xBFa";
    let d_double_utf8 = unwrap_decoded(decode_ingress(
        Input::Utf8Bytes(double_utf8),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_double_utf8.text(), "\u{FEFF}a");
    assert_eq!(d_double_utf8.consumed_signature(), Some(span(ORIG, 0, 3)));

    // BomMode::Text preserves leading signature bytes as U+FEFF.
    let d_keep_le = unwrap_decoded(decode_ingress(
        Input::Utf16LeBytes(&[0xFF, 0xFE, 0x61, 0x00]),
        keep,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_keep_le.text(), "\u{FEFF}a");
    assert_eq!(d_keep_le.consumed_signature(), None);

    let d_keep_utf8 = unwrap_decoded(decode_ingress(
        Input::Utf8Bytes(b"\xEF\xBB\xBFa"),
        keep,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_keep_utf8.text(), "\u{FEFF}a");
    assert_eq!(d_keep_utf8.consumed_signature(), None);

    // Str and Utf16Units ALWAYS treat U+FEFF as text, even under StripEncodedSignature.
    let d_str_bom = unwrap_decoded(decode_ingress(
        Input::Str("\u{FEFF}a"),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_str_bom.text(), "\u{FEFF}a");
    assert_eq!(d_str_bom.consumed_signature(), None);

    let d_units_bom = unwrap_decoded(decode_ingress(
        Input::Utf16Units(&[0xFEFF, 0x0061]),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_units_bom.text(), "\u{FEFF}a");
    assert_eq!(d_units_bom.consumed_signature(), None);
}

#[test]
fn supplementary_scalar_utf16_utf8_backward_and_forward_projection() {
    let strip = IngressConfig::strip_encoded_signature();
    let mut acc = TestAccounting::new(100);

    // UTF-16LE + BOM + "a\u{1F600}b":
    // [0, 2): BOM
    // [2, 4): 'a' -> decoded [0, 1)
    // [4, 8): U+1F600 (D83D DE00) -> decoded [1, 5)
    // [8, 10): 'b' -> decoded [5, 6)
    let le = [0xFF, 0xFE, b'a', 0x00, 0x3D, 0xD8, 0x00, 0xDE, b'b', 0x00];
    let d_le = unwrap_decoded(decode_ingress(
        Input::Utf16LeBytes(&le),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    assert_eq!(d_le.text(), "a\u{1F600}b");
    let (_, le_map, _) = d_le.into_parts();
    let map_le = EditMap::with_ingress(le_map, out_info()).unwrap();

    // Backward attribution from decoded coordinates.
    assert_eq!(
        map_le.attribute_decoded_range(1, 5),
        Attribution::Exact(span(ORIG, 4, 8))
    );
    assert_eq!(
        map_le.attribute_decoded_range(2, 5),
        Attribution::Covering(span(ORIG, 4, 8))
    );

    // Forward projection from original UTF-16LE byte coordinates.
    assert_eq!(
        map_le.project_span(span(ORIG, 0, 2), &mut acc).unwrap(),
        ProjectedSpan::Deleted(Anchor::new(OUT, 0, Affinity::Left))
    );
    assert_eq!(
        map_le.project_span(span(ORIG, 4, 8), &mut acc).unwrap(),
        ProjectedSpan::Exact(span(OUT, 1, 5))
    );
    // Splitting surrogate pair between high [4, 6) and low [6, 8) units.
    assert_eq!(
        map_le.project_span(span(ORIG, 4, 6), &mut acc).unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(OUT, 1, 5)
        }
    );
    // Splitting inside a single 2-byte UTF-16 unit [5, 6).
    assert_eq!(
        map_le.project_span(span(ORIG, 5, 6), &mut acc).unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(OUT, 1, 5)
        }
    );

    // Native UTF-16: "a\u{1F600}b" -> [0x0061, 0xD83D, 0xDE00, 0x0062].
    let units = [0x0061, 0xD83D, 0xDE00, 0x0062];
    let d_units = unwrap_decoded(decode_ingress(
        Input::Utf16Units(&units),
        strip,
        ORIG,
        DEC,
        full_budget(),
    ));
    let (_, units_map, _) = d_units.into_parts();
    let map_units = EditMap::with_ingress(units_map, out_info()).unwrap();
    assert_eq!(
        map_units.attribute_decoded_range(1, 5),
        Attribution::Exact(span(ORIG, 1, 3))
    );
    assert_eq!(
        map_units.project_span(span(ORIG, 1, 3), &mut acc).unwrap(),
        ProjectedSpan::Exact(span(OUT, 1, 5))
    );
    assert_eq!(
        map_units.project_span(span(ORIG, 1, 2), &mut acc).unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(OUT, 1, 5)
        }
    );
}

#[test]
fn budget_cuts_return_incomplete_not_encoding_failure() {
    let strip = IngressConfig::strip_encoded_signature();

    // 1. UTF-8 multibyte sequence cut mid-scalar by input_bytes and by work.
    let utf8_emoji = "\u{1F600}".as_bytes(); // 4 bytes
    for limit in 0..4 {
        assert_eq!(
            decode_ingress(
                Input::Utf8Bytes(utf8_emoji),
                strip,
                ORIG,
                DEC,
                Budget {
                    input_bytes: limit,
                    ..full_budget()
                },
            ),
            IngressDecode::Incomplete(Resource::InputBytes)
        );
        assert_eq!(
            decode_ingress(
                Input::Utf8Bytes(utf8_emoji),
                strip,
                ORIG,
                DEC,
                Budget {
                    work: limit,
                    ..full_budget()
                },
            ),
            IngressDecode::Incomplete(Resource::Work)
        );
        let mut acc = TestAccounting::new(limit);
        assert_eq!(
            decode_ingress_with_accounting(
                Input::Utf8Bytes(utf8_emoji),
                strip,
                ORIG,
                DEC,
                100,
                100,
                &mut acc,
            ),
            IngressDecode::Incomplete(Resource::Work)
        );
    }

    // UTF-8 BOM prefix cut at 1 or 2 bytes.
    let utf8_bom_a = b"\xEF\xBB\xBFa";
    for limit in [1, 2, 3] {
        assert_eq!(
            decode_ingress(
                Input::Utf8Bytes(utf8_bom_a),
                strip,
                ORIG,
                DEC,
                Budget {
                    input_bytes: limit,
                    ..full_budget()
                },
            ),
            IngressDecode::Incomplete(Resource::InputBytes)
        );
    }

    // Genuine EOF truncation IS InvalidUtf8.
    assert_eq!(
        decode_ingress(
            Input::Utf8Bytes(b"a\xE2\x82"),
            strip,
            ORIG,
            DEC,
            full_budget()
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 1, 3),
            EncodingErrorKind::InvalidUtf8,
        ))
    );
    // Invalid byte following valid UTF-8 BOM shifts error span after [0, 3).
    assert_eq!(
        decode_ingress(
            Input::Utf8Bytes(b"\xEF\xBB\xBF\xE2\x28\xA1"),
            strip,
            ORIG,
            DEC,
            full_budget(),
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 3, 4),
            EncodingErrorKind::InvalidUtf8,
        ))
    );

    // 2. UTF-16BE surrogate pair cut between high and low surrogates by input_bytes and work.
    let be_emoji = [0xD8, 0x3D, 0xDE, 0x00];
    for limit in 0..4 {
        assert_eq!(
            decode_ingress(
                Input::Utf16BeBytes(&be_emoji),
                strip,
                ORIG,
                DEC,
                Budget {
                    input_bytes: limit,
                    ..full_budget()
                },
            ),
            IngressDecode::Incomplete(Resource::InputBytes)
        );
    }
    for work in [0, 1] {
        assert_eq!(
            decode_ingress(
                Input::Utf16BeBytes(&be_emoji),
                strip,
                ORIG,
                DEC,
                Budget {
                    work,
                    ..full_budget()
                },
            ),
            IngressDecode::Incomplete(Resource::Work)
        );
    }

    // High surrogate + 1 trailing byte cut by input_limit before the trailing byte -> Incomplete.
    let be_high_odd = [0xFE, 0xFF, 0xD8, 0x00, 0xDC];
    assert_eq!(
        decode_ingress(
            Input::Utf16BeBytes(&be_high_odd),
            strip,
            ORIG,
            DEC,
            Budget {
                input_bytes: 4,
                ..full_budget()
            },
        ),
        IngressDecode::Incomplete(Resource::InputBytes)
    );
    // With input_bytes: 5 it reads the trailing byte and reports UnpairedHighSurrogate [2, 4).
    assert_eq!(
        decode_ingress(
            Input::Utf16BeBytes(&be_high_odd),
            strip,
            ORIG,
            DEC,
            Budget {
                input_bytes: 5,
                ..full_budget()
            },
        ),
        IngressDecode::InvalidEncoding(EncodingFailure::new(
            span(ORIG, 2, 4),
            EncodingErrorKind::UnpairedHighSurrogate,
        ))
    );

    // 3. Native UTF-16 surrogate pair cut by input_bytes (including odd byte cap) and work.
    let native_emoji = [0xD83Du16, 0xDE00];
    for limit in 0..4 {
        assert_eq!(
            decode_ingress(
                Input::Utf16Units(&native_emoji),
                strip,
                ORIG,
                DEC,
                Budget {
                    input_bytes: limit,
                    ..full_budget()
                },
            ),
            IngressDecode::Incomplete(Resource::InputBytes)
        );
    }
    for work in [0, 1] {
        assert_eq!(
            decode_ingress(
                Input::Utf16Units(&native_emoji),
                strip,
                ORIG,
                DEC,
                Budget {
                    work,
                    ..full_budget()
                },
            ),
            IngressDecode::Incomplete(Resource::Work)
        );
    }

    // 4. OutputBytes limit enforced during UTF-16 transcoding, not on zero-copy UTF-8/Str.
    assert_eq!(
        decode_ingress(
            Input::Utf16Units(&[0x0061, 0x0062]),
            strip,
            ORIG,
            DEC,
            Budget {
                output_bytes: 1,
                ..full_budget()
            },
        ),
        IngressDecode::Incomplete(Resource::OutputBytes)
    );
    assert!(matches!(
        decode_ingress(
            Input::Str("ab"),
            strip,
            ORIG,
            DEC,
            Budget {
                output_bytes: 0,
                ..full_budget()
            },
        ),
        IngressDecode::Decoded(_)
    ));
    assert!(matches!(
        decode_ingress(
            Input::Utf8Bytes(b"ab"),
            strip,
            ORIG,
            DEC,
            Budget {
                output_bytes: 0,
                ..full_budget()
            },
        ),
        IngressDecode::Decoded(_)
    ));
}

#[test]
fn empty_and_bom_only_inputs() {
    let strip = IngressConfig::strip_encoded_signature();
    let keep = IngressConfig::strict_text();
    let zero = Budget {
        input_bytes: 0,
        work: 0,
        findings: 0,
        output_bytes: 0,
    };

    for input in [
        Input::Utf8Bytes(b""),
        Input::Str(""),
        Input::Utf16LeBytes(b""),
        Input::Utf16BeBytes(b""),
        Input::Utf16Units(&[]),
    ] {
        for config in [strip, keep] {
            let decoded = unwrap_decoded(decode_ingress(input, config, ORIG, DEC, zero));
            assert_eq!(decoded.text(), "");
            assert_eq!(decoded.consumed_signature(), None);
            assert_eq!(decoded.map().original_len(), 0);
            assert_eq!(decoded.map().decoded_len(), 0);
        }
    }

    // BOM-only with StripEncodedSignature (succeeds even with output_bytes = 0).
    let out_zero = Budget {
        output_bytes: 0,
        ..full_budget()
    };

    let d_u8_bom = unwrap_decoded(decode_ingress(
        Input::Utf8Bytes(b"\xEF\xBB\xBF"),
        strip,
        ORIG,
        DEC,
        out_zero,
    ));
    assert_eq!(d_u8_bom.text(), "");
    assert_eq!(d_u8_bom.consumed_signature(), Some(span(ORIG, 0, 3)));
    assert_eq!(d_u8_bom.map().original_len(), 3);
    assert_eq!(d_u8_bom.map().decoded_len(), 0);

    let d_le_bom = unwrap_decoded(decode_ingress(
        Input::Utf16LeBytes(b"\xFF\xFE"),
        strip,
        ORIG,
        DEC,
        out_zero,
    ));
    assert_eq!(d_le_bom.text(), "");
    assert_eq!(d_le_bom.consumed_signature(), Some(span(ORIG, 0, 2)));
    assert_eq!(d_le_bom.map().original_len(), 2);
    assert_eq!(d_le_bom.map().decoded_len(), 0);

    let d_be_bom = unwrap_decoded(decode_ingress(
        Input::Utf16BeBytes(b"\xFE\xFF"),
        strip,
        ORIG,
        DEC,
        out_zero,
    ));
    assert_eq!(d_be_bom.text(), "");
    assert_eq!(d_be_bom.consumed_signature(), Some(span(ORIG, 0, 2)));
    assert_eq!(d_be_bom.map().original_len(), 2);
    assert_eq!(d_be_bom.map().decoded_len(), 0);
}
