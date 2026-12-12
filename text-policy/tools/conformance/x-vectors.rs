//! Run only with the verified twitter-text extraction vectors staged by check.py.
#![allow(clippy::unwrap_used)]

use super::url;
use crate::Work;

#[test]
#[ignore = "fetch the pinned vectors using tools/conformance/check.py"]
fn twitter_text_url_vectors() {
    let path = std::env::var_os("TEXT_POLICY_X_VECTORS").unwrap();
    let input = std::fs::read_to_string(path).unwrap();
    let mut cases = 0;
    let mut differences = Vec::new();
    for row in input.lines() {
        let (draft, expected) = row.split_once('\t').unwrap();
        let draft = decode(draft);
        let urls = url::extract(&draft, &mut Work::new(8_388_608)).unwrap();
        let actual: Vec<_> = urls.iter().map(|url| &draft[url.source.clone()]).collect();
        let expected: Vec<_> = expected
            .split(',')
            .filter(|field| !field.is_empty())
            .map(|field| {
                if let Some((from, rest)) = field.split_once(':') {
                    let (to, hex) = rest.split_once(':').unwrap();
                    (
                        Some((from.parse::<usize>().unwrap(), to.parse::<usize>().unwrap())),
                        decode(hex),
                    )
                } else {
                    (None, decode(field))
                }
            })
            .collect();
        let spellings: Vec<_> = expected.iter().map(|(_, url)| url.as_str()).collect();
        cases += 1;
        if actual != spellings {
            differences.push(format!("case {cases}: {actual:?}, expected {spellings:?}"));
            continue;
        }
        for (url, (offsets, _)) in urls.iter().zip(expected) {
            if let Some(offsets) = offsets {
                let actual = (
                    draft[..url.source.start].chars().count(),
                    draft[..url.source.end].chars().count(),
                );
                if actual != offsets {
                    differences.push(format!("case {cases}: {actual:?}, expected {offsets:?}"));
                    break;
                }
            }
        }
    }
    println!(
        "twitter-text URL vectors: {cases} cases, {} disagreements",
        differences.len()
    );
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

fn decode(hex: &str) -> String {
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    assert!(rest.is_empty());
    String::from_utf8(
        pairs
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect(),
    )
    .unwrap()
}
