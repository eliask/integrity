#![forbid(unsafe_code)]

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, GeneralCategory, JoinControl, NoncharacterCodePoint,
    VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};

use bounded_unicode::{
    CLASS_BIDI_CONTROL, CLASS_CANCEL_TAG, CLASS_CC, CLASS_CF, CLASS_CN, CLASS_CO,
    CLASS_DEFAULT_IGNORABLE_CODE_POINT, CLASS_JOIN_CONTROL, CLASS_LANGUAGE_TAG,
    CLASS_NONCHARACTER_CODE_POINT, CLASS_TAG_PAYLOAD, CLASS_VARIATION_SELECTOR, CLASS_WHITE_SPACE,
    scalar_classes,
};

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
        let actual = scalar_classes(scalar);
        let mut expected = match categories.get(scalar) {
            GeneralCategory::Control => CLASS_CC,
            GeneralCategory::Format => CLASS_CF,
            GeneralCategory::PrivateUse => CLASS_CO,
            GeneralCategory::Unassigned => CLASS_CN,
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
