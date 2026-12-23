//! The battery's evaluator: admits each case under its policy and prints one outcome line per
//! case, in input order. `run.py` writes the cases and reads the outcomes.
//!
//! Input line: `POLICY<TAB>HEX`, where POLICY is a short form or pinned string, expanded under
//! the newest installed edition, and HEX the case's bytes, admitted as UTF-8.
//! Output line: `pass`, `pass<TAB>RULES` with the repaired rules, `refuse<TAB>SUBJECTS` with each
//! refused subject and its match kinds, or `error<TAB>MESSAGE`.

use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufRead, Write};

use text_policy::{Admission, Edition, Input, Options, Policy, Reason};

fn kind_name(reason: &Reason) -> String {
    match reason {
        Reason::InvalidEncoding(_) => "encoding".to_owned(),
        Reason::Rule { id, .. } | Reason::RepairConflict { id, .. } => id.as_str().to_owned(),
        Reason::OutsideRepertoire { kind } => {
            let kind = format!("{kind:?}");
            let kind = kind.split([' ', '{']).next().unwrap_or_default().to_owned();
            format!("repertoire:{kind}")
        }
        Reason::Limit {
            unit, direction, ..
        } => format!("limit:{}:{}", unit.id(), direction.id()),
        _ => "unknown".to_owned(),
    }
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let digits = hex.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(text, 16).ok()
        })
        .collect()
}

fn outcome(policy: &Policy, bytes: &[u8], options: &Options) -> String {
    match policy.admit(Input::utf8_bytes(bytes), options) {
        Ok(Admission::Pass(accepted)) => {
            let rules: BTreeSet<&str> = accepted
                .repairs()
                .iter()
                .map(|repair| repair.rule().as_str())
                .collect();
            if rules.is_empty() {
                "pass".to_owned()
            } else {
                format!("pass\t{}", rules.into_iter().collect::<Vec<_>>().join(","))
            }
        }
        Ok(Admission::Refuse(refused)) => {
            let subjects: BTreeSet<String> = refused
                .violations()
                .iter()
                .map(|violation| kind_name(violation.reason()))
                .collect();
            format!(
                "refuse\t{}",
                subjects.into_iter().collect::<Vec<_>>().join(",")
            )
        }
        Err(error) => format!("error\t{error}"),
    }
}

fn main() -> io::Result<()> {
    let Some(edition) = Edition::newest() else {
        return Err(io::Error::other("no installed edition"));
    };
    let options = Options::for_max_input(1 << 20);
    let mut policies: HashMap<String, Result<Policy, String>> = HashMap::new();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let line = line?;
        let Some((policy, hex)) = line.split_once('\t') else {
            writeln!(out, "error\tmalformed case line")?;
            continue;
        };
        let compiled = policies.entry(policy.to_owned()).or_insert_with(|| {
            Policy::parse_or_expand(policy, edition).map_err(|error| error.to_string())
        });
        let result = match (compiled, decode_hex(hex)) {
            (Ok(policy), Some(bytes)) => outcome(policy, &bytes, &options),
            (Err(error), _) => format!("error\tpolicy: {error}"),
            (_, None) => "error\tmalformed hex".to_owned(),
        };
        writeln!(out, "{result}")?;
    }
    out.flush()
}
