//! The label a reader sees for a policy, saying what it checks. The inspector and the debugger
//! include this file, so a policy gets the same label in both, however it was built or read; it
//! is not part of the library.

use text_policy::{Action, BomMode, LimitBounds, Policy, PresetId, RuleId, Unit};

/// Changed rules up to which a policy reads as a preset, modified.
const MODIFIED_RULES: usize = 3;
/// Rules a summary names one by one; more are counted.
const NAMED_RULES: usize = 3;

/// How much a label says.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Detail {
    /// For a view that shows the policy's packs, limits and rules beside its label, as the
    /// debugger's policy panel does: `prose@1`, `prose@1, modified`, `Selected checks (2 rules,
    /// latin-text@1)`.
    Compact,
    /// For a headline that is the only place the policy is described, as the inspector's is:
    /// the changed or selected rules, the packs and the limits, as in `prose@1, modified
    /// (rejects emoji@1, latin-text@1)`.
    Full,
}

/// What `policy` checks:
///
/// - the preset whose rules it has exactly, such as `prose@1`;
/// - `prose@1, modified`, for the preset it differs from in at most three rules, when it keeps
///   more of that preset's rules than it changes: `--reject bidi-controls@1` alone is a selected
///   check, not `source@1` with three rules permitted;
/// - `Selected checks (2 rules)`, or with [`Detail::Full`] and at most three rules
///   `Selected checks (rejects bidi-controls@1)`;
/// - `Writing systems only (latin-text@1)`;
/// - `Length only (1 to 40 graphemes)`;
/// - `No field restrictions`.
///
/// Packs and length limits follow in the parentheses of a summary, and with [`Detail::Full`]
/// after a preset's name too, with a modified preset's changed rules.
pub(crate) fn policy_label(policy: &Policy, detail: Detail) -> String {
    let full = detail == Detail::Full;
    let mut extras: Vec<String> = Vec::new();
    let repertoire = policy.repertoire();
    let scalars = repertoire.scalar_set();
    if let Some(packs) = repertoire.pack_set() {
        let mut pack_names: Vec<&str> = packs.iter().map(|pack| pack.as_str()).collect();
        if !scalars.is_empty() {
            let suffix = if scalars.len() <= 3 {
                let parts: Vec<String> = scalars.iter().map(|s| format!("+{s}")).collect();
                format!("({})", parts.join(", "))
            } else {
                format!("(+{} ranges)", scalars.len())
            };
            if let Some(last) = pack_names.pop() {
                extras.extend(pack_names.into_iter().map(str::to_owned));
                extras.push(format!("{last} {suffix}"));
            }
        } else {
            extras.extend(pack_names.into_iter().map(str::to_owned));
        }
    } else if !scalars.is_empty() {
        if scalars.len() <= 3 {
            extras.extend(scalars.iter().map(|s| s.to_string()));
        } else {
            extras.push(format!("{} character ranges", scalars.len()));
        }
    }
    extras.extend(length_words(policy));
    // Length limits and byte-order-mark handling other than the preset's change a preset as
    // other modifiers do, in both labels, so the debugger and the inspector call it modified
    // alike; the compact label leaves them to the view.
    if let Some(preset) = policy.preset() {
        let bom = bom_change(policy, preset);
        let modified = !length_words(policy).is_empty() || bom.is_some();
        extras.extend(bom);
        let name = if modified {
            format!("{}, modified", preset.as_str())
        } else {
            preset.as_str().to_owned()
        };
        return with_parts(&name, if full { &extras } else { &[] });
    }
    let rules = policy.rules().count();
    let nearest = PresetId::ALL
        .iter()
        .map(|&preset| (changes(policy, preset), preset))
        .min_by_key(|(changed, _)| changed.len());
    if rules > 0
        && let Some((mut changed, preset)) = nearest
        && changed.len() <= MODIFIED_RULES
        && kept(policy, preset) > changed.len()
    {
        if !full {
            changed.clear();
        } else {
            changed.extend(bom_change(policy, preset));
            changed.extend(extras);
        }
        return with_parts(&format!("{}, modified", preset.as_str()), &changed);
    }
    if rules > 0 {
        let mut parts: Vec<String> = if !full || rules > NAMED_RULES {
            vec![format!("{rules} rule{}", if rules == 1 { "" } else { "s" })]
        } else {
            policy
                .rules()
                .map(|(rule, action)| format!("{} {}", verb(action), rule.as_str()))
                .collect()
        };
        parts.extend(extras);
        return with_parts("Selected checks", &parts);
    }
    if !policy.repertoire().is_unrestricted() {
        return with_parts("Writing systems only", &extras);
    }
    if !extras.is_empty() {
        return with_parts("Length only", &extras);
    }
    "No field restrictions".to_owned()
}

/// How many of `preset`'s rules `policy` keeps with the same action.
fn kept(policy: &Policy, preset: PresetId) -> usize {
    preset
        .expansion()
        .iter()
        .filter(|&&(rule, action)| policy.action(rule) == action)
        .count()
}

/// Each rule whose action differs from `preset`'s, as `rejects ID`, `repairs ID` or
/// `permits ID`, in catalogue order.
fn changes(policy: &Policy, preset: PresetId) -> Vec<String> {
    RuleId::ALL
        .iter()
        .filter_map(|&rule| {
            let preset_action = preset
                .expansion()
                .iter()
                .find(|(listed, _)| *listed == rule)
                .map_or(Action::Permit, |&(_, action)| action);
            let action = policy.action(rule);
            (action != preset_action).then(|| format!("{} {}", verb(action), rule.as_str()))
        })
        .collect()
}

/// How `policy` handles a leading byte-order mark where `preset` handles it otherwise:
/// `source@1` reads a file's signature as its encoding, the other presets read U+FEFF as text.
fn bom_change(policy: &Policy, preset: PresetId) -> Option<String> {
    (policy.bom() != preset.bom()).then(|| {
        if policy.bom() == BomMode::StripEncodedSignature {
            "strips a byte-order mark".to_owned()
        } else {
            "reads a byte-order mark as text".to_owned()
        }
    })
}

const fn verb(action: Action) -> &'static str {
    match action {
        Action::Reject => "rejects",
        Action::Repair => "repairs",
        Action::Permit => "permits",
    }
}

fn with_parts(label: &str, parts: &[String]) -> String {
    if parts.is_empty() {
        label.to_owned()
    } else {
        format!("{label} ({})", parts.join(", "))
    }
}

/// Each length bound of `policy`: `1 to 40 graphemes`, `exactly 8 bytes`, `at least 1 scalar`
/// or `at most 64 UTF-16 units`.
fn length_words(policy: &Policy) -> Vec<String> {
    [
        (Unit::Graphemes, "grapheme"),
        (Unit::Scalars, "scalar"),
        (Unit::Utf16Units, "UTF-16 unit"),
        (Unit::Bytes, "byte"),
    ]
    .into_iter()
    .filter_map(|(unit, noun)| {
        let LimitBounds { min, max } = policy.limit(unit);
        let plural = |n: u64| if n == 1 { "" } else { "s" };
        match (min, max) {
            (Some(min), Some(max)) if min == max => {
                Some(format!("exactly {max} {noun}{}", plural(max)))
            }
            (Some(min), Some(max)) => Some(format!("{min} to {max} {noun}{}", plural(max))),
            (Some(min), None) => Some(format!("at least {min} {noun}{}", plural(min))),
            (None, Some(max)) => Some(format!("at most {max} {noun}{}", plural(max))),
            (None, None) => None,
        }
    })
    .collect()
}
