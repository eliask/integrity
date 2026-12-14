#![forbid(unsafe_code)]

use icu_properties::props::{
    BidiControl, DefaultIgnorableCodePoint, GeneralCategory, JoinControl, NoncharacterCodePoint,
    VariationSelector, WhiteSpace,
};
use icu_properties::{CodePointMapData, CodePointSetData};

use bounded_unicode::{Edition, ScalarClasses};

fn main() {
    let categories = CodePointMapData::<GeneralCategory>::new();
    let noncharacter = CodePointSetData::new::<NoncharacterCodePoint>();
    let binaries = [
        (
            ScalarClasses::BIDI_CONTROL,
            CodePointSetData::new::<BidiControl>(),
        ),
        (
            ScalarClasses::DEFAULT_IGNORABLE,
            CodePointSetData::new::<DefaultIgnorableCodePoint>(),
        ),
        (
            ScalarClasses::JOIN_CONTROL,
            CodePointSetData::new::<JoinControl>(),
        ),
        (ScalarClasses::NONCHARACTER, noncharacter.clone()),
        (
            ScalarClasses::VARIATION_SELECTOR,
            CodePointSetData::new::<VariationSelector>(),
        ),
        (
            ScalarClasses::WHITE_SPACE,
            CodePointSetData::new::<WhiteSpace>(),
        ),
    ];
    let tags = ScalarClasses::TAG_PAYLOAD
        .union(ScalarClasses::LANGUAGE_TAG)
        .union(ScalarClasses::CANCEL_TAG);
    let mut count = 0;
    for scalar in '\0'..=char::MAX {
        let cp = u32::from(scalar);
        let actual = Edition::U18_0_2026.scalar_classes(scalar);
        let mut expected = match categories.get(scalar) {
            GeneralCategory::Control => ScalarClasses::CC,
            GeneralCategory::Format => ScalarClasses::CF,
            GeneralCategory::PrivateUse => ScalarClasses::CO,
            GeneralCategory::Unassigned => ScalarClasses::CN,
            _ => ScalarClasses::EMPTY,
        };
        for (flag, set) in &binaries {
            if set.contains(scalar) {
                expected = expected.union(*flag);
            }
        }
        assert_eq!(actual.difference(tags), expected, "U+{cp:04X}");
        count += 1;
    }
    println!(
        "ICU4X comparison checked four categories and six binary properties for {count} scalars with 0 disagreements."
    );
}
