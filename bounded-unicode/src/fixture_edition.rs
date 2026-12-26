//! The test-only fixture edition, `u18.0.0-e18.0-cldr49-r99`: edition 1's data with a small
//! declared delta, which `text-policy/tests/edition-matrix/fixture.py` derives into the directory
//! that `EDITION_FIXTURE_DIR` names. It exists to test adding, combining and half installing
//! editions. Only `--cfg edition_fixture` or `--cfg edition_fixture_unicode_only` compiles it, so
//! no Cargo feature, and no shipped build, installs it. It shares edition 1's normalization
//! tables, which the fixture script checks.

// Each generated module defines constants that only some features use.
#[allow(dead_code)]
mod properties {
    include!(concat!(
        env!("EDITION_FIXTURE_DIR"),
        "/bounded-unicode/generated_properties.rs"
    ));
}
#[allow(dead_code)]
mod names {
    include!(concat!(
        env!("EDITION_FIXTURE_DIR"),
        "/bounded-unicode/generated_scalar_names.rs"
    ));
}
#[cfg(feature = "anatomy")]
mod anatomy {
    include!(concat!(
        env!("EDITION_FIXTURE_DIR"),
        "/bounded-unicode/generated_anatomy.rs"
    ));
}

#[cfg(feature = "scalar-names")]
static COMPRESSED_NAMES: crate::names::CompressedNames = crate::names::CompressedNames {
    algo_hex_prefixes: names::ALGO_HEX_PREFIXES,
    tangut_component_ranges: names::TANGUT_COMPONENT_RANGES,
    group_size: names::NAME_GROUP_SIZE,
    sym_counts: names::NAME_SYM_COUNTS,
    sym_symbols: names::NAME_SYM_SYMBOLS,
    sym_lut: crate::names::huffman_lut(names::NAME_SYM_COUNTS, names::NAME_SYM_SYMBOLS),
    dist_counts: names::NAME_DIST_COUNTS,
    dist_symbols: names::NAME_DIST_SYMBOLS,
    dist_lut: crate::names::huffman_lut(names::NAME_DIST_COUNTS, names::NAME_DIST_SYMBOLS),
    runs: names::NAME_RUNS,
    block_offsets: names::NAME_BLOCK_OFFSETS,
    stream: names::NAME_STREAM,
};

#[cfg(feature = "anatomy")]
static ANATOMY_TABLES: crate::anatomy::AnatomyTables = crate::anatomy::AnatomyTables {
    top: anatomy::ANATOMY_TOP,
    mid: anatomy::ANATOMY_MID,
    pages: anatomy::ANATOMY_PAGES,
    leaf: anatomy::ANATOMY_LEAF,
    script_extensions: anatomy::ANATOMY_SCRIPT_EXTENSIONS,
    script_codes: anatomy::RAW_SCRIPT_CODES,
    script_names_bytes: anatomy::RAW_SCRIPT_NAMES_BYTES,
    script_names_offsets: anatomy::RAW_SCRIPT_NAMES_OFFSETS,
    script_count: anatomy::RAW_SCRIPT_COUNT,
    common_id: anatomy::RAW_SCRIPT_COMMON_ID,
    inherited_id: anatomy::RAW_SCRIPT_INHERITED_ID,
    unknown_id: anatomy::RAW_SCRIPT_UNKNOWN_ID,
};

// Edition 1's normalization tables, which fixture.py checks the fixture's inputs reproduce.
pub(crate) static BACKEND: crate::EditionBackend = edition_backend!(
    properties,
    names,
    crate::normalization::tables,
    COMPRESSED_NAMES,
    ANATOMY_TABLES
);
