#![forbid(unsafe_code)]

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, GeneralCategory, JoinControl, NoncharacterCodePoint,
    VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};

// The included file also declares tables this comparison does not use.
#[allow(dead_code)]
enum DecompositionTag {
    Font,
    Super,
    Sub,
    Circle,
    Square,
}

#[allow(dead_code)]
mod checks {
    pub(super) enum JoiningType {
        JoinCausing,
        Dual,
        Left,
        Right,
        Transparent,
    }
}

#[allow(dead_code)]
#[path = "../../../src/generated_properties.rs"]
mod properties;
use properties::*;

fn main() {
    let categories = CodePointMapData::<GeneralCategory>::new();
    let noncharacter = CodePointSetData::new::<NoncharacterCodePoint>();
    let binaries = [
        (CLASS_BIDI_CONTROL, CodePointSetData::new::<BidiControl>()),
        (
            CLASS_DEFAULT_IGNORABLE_CODE_POINT,
            CodePointSetData::new::<DefaultIgnorableCodePoint>(),
        ),
        (CLASS_JOIN_CONTROL, CodePointSetData::new::<JoinControl>()),
        (CLASS_NONCHARACTER_CODE_POINT, noncharacter.clone()),
        (
            CLASS_VARIATION_SELECTOR,
            CodePointSetData::new::<VariationSelector>(),
        ),
        (CLASS_WHITE_SPACE, CodePointSetData::new::<WhiteSpace>()),
    ];
    let mut count = 0;
    for scalar in '\0'..=char::MAX {
        let cp = u32::from(scalar);
        let index = SCALAR_CLASSES.partition_point(|&(start, _, _)| start <= cp);
        let actual = index
            .checked_sub(1)
            .and_then(|i| SCALAR_CLASSES.get(i))
            .filter(|&&(_, end, _)| cp <= end)
            .map_or(0, |&(_, _, flags)| flags);
        let mut expected = match categories.get(scalar) {
            GeneralCategory::Control => CLASS_CC,
            GeneralCategory::Format => CLASS_CF,
            GeneralCategory::PrivateUse => CLASS_CO,
            GeneralCategory::Unassigned if !noncharacter.contains(scalar) => CLASS_CN,
            _ => 0,
        };
        for (flag, set) in &binaries {
            if set.contains(scalar) {
                expected |= flag;
            }
        }
        let tags = CLASS_TAG_PAYLOAD | CLASS_LANGUAGE_TAG | CLASS_CANCEL_TAG;
        assert_eq!(actual & !tags, expected, "U+{cp:04X}");
        count += 1;
    }
    println!(
        "ICU4X comparison checked four categories and six binary properties for {count} scalars with 0 disagreements."
    );
}
