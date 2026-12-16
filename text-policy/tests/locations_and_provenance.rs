//! Tests for the location and source metadata types that ledger records and refusals carry.
#![allow(clippy::panic, clippy::unwrap_used)]

use std::collections::HashSet;

use text_policy::{
    Affinity, Anchor, Offset, OffsetUnit, SourceEncoding, SourceId, SourceInfo, SourceStage, Span,
    SpanSet,
};

fn span(source: SourceId, start: Offset, end: Offset) -> Span {
    Span::new(source, start, end).unwrap()
}

#[test]
fn location_type_invariants() {
    let s0 = SourceId::new(10);
    let s1 = SourceId::new(20);
    assert_eq!(s0.raw(), 10);
    assert!(s0 < s1);
    let mut ids = HashSet::new();
    ids.insert(s0);
    ids.insert(s1);
    assert_eq!(ids.len(), 2);

    let info = SourceInfo::new(
        s0,
        SourceEncoding::Utf16Le,
        OffsetUnit::Bytes,
        SourceStage::Original,
    );
    assert_eq!(info.id(), s0);
    assert_eq!(info.encoding(), SourceEncoding::Utf16Le);
    assert_eq!(info.offset_unit(), OffsetUnit::Bytes);
    assert_eq!(info.stage(), SourceStage::Original);

    assert!(Span::new(s0, 5, 4).is_none());
    let empty = Span::new(s0, 3, 3).unwrap();
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert_eq!(empty.as_usize_range(), Some(3..3));

    let sp = Span::new(s0, 2, 7).unwrap();
    assert!(!sp.is_empty());
    assert_eq!(sp.len(), 5);
    assert_eq!(sp.as_usize_range(), Some(2..7));

    // SpanSet invariants: non-empty, uniform source, sorted, strictly disjoint & non-adjacent.
    assert!(SpanSet::new(vec![]).is_none());
    assert!(SpanSet::new(vec![span(s0, 0, 2), span(s1, 3, 5)]).is_none());
    assert!(SpanSet::new(vec![span(s0, 3, 5), span(s0, 0, 2)]).is_none());
    assert!(SpanSet::new(vec![span(s0, 0, 3), span(s0, 2, 5)]).is_none());
    assert!(SpanSet::new(vec![span(s0, 0, 2), span(s0, 2, 5)]).is_none());

    let set = SpanSet::new(vec![span(s0, 0, 2), span(s0, 4, 7)]).unwrap();
    assert_eq!(set.source(), s0);
    assert_eq!(set.spans().len(), 2);
    assert_eq!(set.covering_span(), span(s0, 0, 7));

    let anchor = Anchor::new(s0, 4, Affinity::Right);
    assert_eq!(anchor.source(), s0);
    assert_eq!(anchor.offset(), 4);
    assert_eq!(anchor.affinity(), Affinity::Right);
}
