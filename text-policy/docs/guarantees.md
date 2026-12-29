# Guarantees, limits and measured costs

A pinned `tp1:` string gets the same decision, accepted text, repairs and violations in every build that installs its edition and definitions, and every call either completes within its caps or returns an `OperationError` with no result. Depend on the stable operations below, check the inspection format tag before reading an inspection, size caps with `Options::for_max_input` from the longest input you accept, and enforce any deadline outside the call. [Rust API guide](design.md) · [Policy string](../spec/policy-string-1.md) · [Evaluation contract](../spec/core-1.md)

## Stability tiers

- **Stable:** the first release's compatibility promise. These operations keep their signatures and meaning; types marked `#[non_exhaustive]` can gain variants and fields.
- **Experimental:** a refusal's findings with their names and descriptions, the checks a refusal left unrun, inspection, review, transforms and cleaning, the one-call check, scalar names and batch admission. In C they are experimental tier 7, one table of functions that the stable `tp_experimental_api(7)` returns, or `NULL` when a library has no tier 7; a native library exports none of them by name, so a release can replace or drop the tier and a program built for it still starts and admits. Inspection results also carry the format tag `inspection-experimental-3` (`INSPECTION_FORMAT`). Any release can change the tier, and a release that changes inspection's vocabulary, counting rules or result shape changes the tag. Rust source compatibility of the experimental types is not promised either.
- **Integration:** the shared catalogue's English text, which the bindings, the inspector, the debugger and the extension all show and any release can reword, though its IDs stay; and helpers for the co-shipped inspector and debugger only, with no promise.

- `Edition::installed`, `newest`, `from_id`, `id`, `digest`, `manifest_json`, `unicode_version`, `emoji_version`, `cldr_version`, `classes`; `Edition::U18`
  - **Tier.** Stable
  - **Tested in.** [edition_identity.rs](../tests/edition_identity.rs) · [edition_manifest.rs](../tests/edition_manifest.rs)
- `PolicyBuilder::new(edition)`, `preset`, `action`, `repertoire`, `limit`, `bom`, `build`
  - **Tier.** Stable
  - **Tested in.** [policy_builder.rs](../tests/policy_builder.rs)
- `Policy::parse` (pinned strings only), `as_str`, `edition`, `action`, `rules`, `repertoire`, `limit`, `bom`, `preset`, `with_edition`, `into_builder`, `options_for_input`, `admit`; equality and hashing by the pinned string
  - **Tier.** Stable
  - **Tested in.** [policy_builder.rs](../tests/policy_builder.rs) · [conformance_vectors.rs](../tests/conformance_vectors.rs)
- `Policy::parse_or_expand`, which also expands a short form under the edition its caller passes
  - **Tier.** Stable, for entry points where people type policies
  - **Tested in.** [`short_forms_expand_to_their_pinned_strings_and_strict_readers_refuse_them` in policy_string.rs](../src/policy_string.rs) · [policy_string_examples.rs](../tests/policy_string_examples.rs) · [inspector_cli.rs](../tests/inspector_cli.rs)
- `PresetId`, `RuleId` (with `repair_impact`), `PackId`, `PackSet`, `Repertoire`, `Action`, `BomMode`, `Unit`, `LimitBounds`, `MAX_POLICY_INT`, `RepairImpact`; `PolicyStringError` (`kind`, `span`), `PolicyStringErrorKind`, `BuildError`, `UnknownId`
  - **Tier.** Stable
  - **Tested in.** [versioned_ids.rs](../tests/versioned_ids.rs) · [policy_builder.rs](../tests/policy_builder.rs) · [`invalid_vectors_fail_with_their_errors` in policy_string.rs](../src/policy_string.rs) · [policy_string_examples.rs](../tests/policy_string_examples.rs)
- `Options::for_max_input`, `with_input_bytes`, `with_output_bytes`, `with_storage_bytes`, `with_diagnostic` and their accessors; `OperationError` and `resource_failure`, `ResourceFailure`, `Resource`
  - **Tier.** Stable
  - **Tested in.** [core_rules.rs](../tests/core_rules.rs) · [properties.rs](../tests/properties.rs) · [diagnostics.rs](../tests/diagnostics.rs)
- `Input::str`, `utf8_bytes`, `utf16_le_bytes`, `utf16_be_bytes`, `utf16_units`, `encoding`, `offset_unit`, `is_empty`; `IngressInfo`, `SourceEncoding`, `OffsetUnit`, `EncodingFailure` (`kind`, `location`), `EncodingErrorKind`
  - **Tier.** Stable
  - **Tested in.** [ingress.rs](../tests/ingress.rs)
- `Admission` and `try_into_owned`; `Accepted::as_str`, `into_cow`, `counts`, `repairs`, `ingress`, `try_into_owned`; `Counts`
  - **Tier.** Stable
  - **Tested in.** [evaluation_types.rs](../tests/evaluation_types.rs) · [field_profiles.rs](../tests/field_profiles.rs)
- `RepairLedger::get`, `iter`, `len`, `is_empty`; `Repairs`; `Repair::rule`, `before`, `replacement`, `source`, `surviving`
  - **Tier.** Stable
  - **Tested in.** [repair_ledger.rs](../tests/repair_ledger.rs) · [conformance_vectors.rs](../tests/conformance_vectors.rs)
- `Attribution` (`Exact`, `Disjoint`, `Covering`), `Location` (`Exact`, `Disjoint`, `Covering`, `WholeField`), `Spans::iter`, `covering`, `SpansIter`, `MAX_LOCATION_SPANS`
  - **Tier.** Stable
  - **Tested in.** [locations_and_provenance.rs](../tests/locations_and_provenance.rs)
- `Refused::at`, `violations`, `total`, `is_truncated`, `count`, `counts`, `ingress`, `diagnostic`; `Violation::at`, `reason`, `location`; `Reason` (`subject`, `kind`, `describe`), `Subject`, `CheckPoint`, `Direction`, `ConflictCause`, `Diagnostic`, `WITNESSES`; `MatchKind` (`scalar`, `label`), `Classes`, `Class`, `DecompositionTag`
  - **Tier.** Stable
  - **Tested in.** [evaluation_types.rs](../tests/evaluation_types.rs) · [conformance_vectors.rs](../tests/conformance_vectors.rs) · [core_rules.rs](../tests/core_rules.rs)
- C: `tp_abi_version` and `tp_abi_compatible`, `tp_status_name`, `tp_editions_json`, `tp_options_for_max_input`, `tp_policy_options_for_input`, `tp_catalogue_json`, `tp_explain`, the `tp_policy_parse`, `tp_policy_error_is_unavailable`, `tp_policy_string`, `tp_policy_settings_json`, `tp_policy_with_edition` and `tp_policy_builder_*` functions, `tp_admit_bytes`, `tp_admit_utf16`, `tp_admission_outcome`, `tp_admission_accepted_utf8`, `tp_admission_refusal_info`, `tp_admission_violation`, `tp_admission_json`, `tp_experimental_api` and `tp_experimental_v7`, `tp_options_t`, `tp_policy_error_t`, `tp_violation_t`, `tp_diagnostic_t`, `tp_refusal_info_t` and their `_INIT` macros, `tp_policy_free`, `tp_admission_free`, and in a WebAssembly module alone `tp_wasm_alloc` and `tp_wasm_dealloc`; the `TP_STR` macro; the header's text-writer, diagnostic, lifetime, threading, layout, capacity and open-value rules. A minor version only adds; the text `tp_explain`, `tp_catalogue_json` and the diagnostics give is integration tier
  - **Tier.** Stable, ABI version 1.0
  - **Tested in.** [ffi_abi.rs](../../text-policy-ffi/tests/ffi_abi.rs) · [c_smoke.c](../../text-policy-ffi/tests/c_smoke.c) · [check_c.py](../../text-policy-ffi/tests/check_c.py) · [Python suite](../../text-policy-ffi/bindings/python/test_text_policy.py) · [JS/WASM suite](../../text-policy-ffi/bindings/js/test.mjs)
- Python `text_policy`: `editions`, `catalogue`, `explain`, `utf16_range`, `Options` and `Options.for_max_input`, `Policy.parse`, `Policy.build`, a policy's `policy_string`, `settings`, `with_edition`, `options_for_input`, `options_for_text`, `admit` and `close`, and its equality; `Accepted`, `Refused`, `KeptList`, `PolicySettings`, `Bounds`; the records `Unit`, `Counts`, `Ingress`, `Location` (`ExactLocation`, `DisjointLocation`, `CoveringLocation`, `WholeFieldLocation`), `Source`, `Repair`, `Match`, `Reason` (`RuleReason`, `RepertoireReason`, `RepairConflictReason`, `LimitReason`, `InvalidEncodingReason`), `Stage` (`CheckStage`, `RepairStage`), `Subject` (`RuleSubject`, `RepertoireSubject`, `LimitSubject`, `EncodingSubject`), `SubjectCount`, `Violation`, `Diagnostic`, and the catalogue's `Catalogue`, `CatalogueEdition`, `CataloguePreset`, `CataloguePack`, `CatalogueRule`, `CatalogueUnit`, `CatalogueCheck`, `CatalogueReason`, `CatalogueReviewReason`; `TextPolicyError` (`status`, `kind`, `span`, `requested_edition`, `installed_editions`, `resource`, `limit`, `actual`, `actual_exact`, `unit`, `is_unavailable()`); `Status`, `Outcome`, `Encoding`, `PolicyErrorKind` and the `STATUS_`, `OUTCOME_` and `ENCODING_` constants; `ABI_VERSION_MAJOR`, `ABI_VERSION_MINOR`
  - **Tier.** Stable, as the admission they call
  - **Tested in.** [Python suite](../../text-policy-ffi/bindings/python/test_text_policy.py)
- JavaScript `text-policy`: `loadTextPolicy` and, on what it returns, `Policy.parse`, `Policy.build`, `editions`, `catalogue`, `explain`, `Options` and `Options.forMaxInput`; a policy's `policyString`, `equals`, `settings`, `withEdition`, `optionsForInput`, `optionsForText`, `admit` and `dispose`, and its `violations` with `total` and `truncated`; `TextPolicyError` (`status`, `statusName`, `kind`, `kindName`, `span`, `requestedEdition`, `installedEditions`, `resource`, `limit`, `actual`, `actualExact`, `unit`, `isUnavailable()`); the type declarations in `text-policy.d.ts`; the `STATUS_`, `OUTCOME_`, `ENCODING_` and `POLICY_ERROR_` constants; `ABI_VERSION_MAJOR`, `ABI_VERSION_MINOR`
  - **Tier.** Stable, as the admission they call
  - **Tested in.** [JS/WASM suite](../../text-policy-ffi/bindings/js/test.mjs)
- `text_policy::inspection`: `inspect`, `InspectionRequest`, `DetailRequest`, `FeatureSelection`, `Vocabulary`, `Feature`, `FeatureKind`, `CountUnit`, `UnavailableFeature`, `InvisibleExemption`, `Inspection`, `FeatureCount`, `Occurrence`, `CharacterInfo`, `ScriptCount`, `ScalarFacts`, `Detail`, `InspectionOutcome`, `INSPECTION_FORMAT`, `FEATURE_DIGEST_DOMAIN`; `text_policy::inspection::review`: `review`, `write_json`, `ReviewRequest`, `Medium`, `Review`, `ReviewOutcome`, `ReviewLocation`, `ReviewClass`, `Reason`, `Reasons`, `Rules`, `Outcome`, `Verdict`, `TagText`, `PossibleBytes`, `WordLetters`, `OddLetter`, `CLASSIFICATION`, `RULES`, `DEFAULT_SHOWN`
  - **Tier.** Experimental
  - **Tested in.** [inspection.rs](../tests/inspection.rs) · [scripts.rs](../tests/scripts.rs) · [review.rs](../tests/review.rs)
- C: every member of `tp_experimental_v7_t`: the findings (`admission_checks_not_run`, `admission_finding_count`, `admission_finding`, `admission_finding_reason`, `admission_finding_name`, `admission_finding_describe`, `admission_findings_json`), inspection (`inspection_format`, `inspect_bytes`, `inspect_utf16`, `inspection_outcome`, `inspection_json`, `inspection_free`), review (`review_bytes`, `review_utf16`, `review_outcome`, `review_json`, `review_free`), transforms and cleaning (`transform_bytes`, `transform_utf16`, `clean_bytes`, `clean_utf16`, `cleaning_outcome`, `cleaning_proposed_utf8`, `cleaning_admission`, `cleaning_json`, `cleaning_free`), the one-call check (`check_bytes`, `check_utf16`), `scalar_name` and batch admission (`admit_many`); `tp_finding_t`, `tp_inspection_request_t`, `tp_input_t`, and the `TP_CHECK_`, `TP_INSPECTION_`, `TP_MEDIUM_`, `TP_REVIEW_` and `TP_CLEANING_` constants. Their layouts are exact for the tier
  - **Tier.** Experimental, tier 7
  - **Tested in.** [ffi_abi.rs](../../text-policy-ffi/tests/ffi_abi.rs) · [Python suite](../../text-policy-ffi/bindings/python/test_text_policy.py) · [JS/WASM suite](../../text-policy-ffi/bindings/js/test.mjs)
- Python: a refusal's `findings` and `descriptions`, with `Findings`, `Finding`, `FindingReason` and `EditedCharacter`; `inspect`, `Inspection`, `InvalidEncoding`, `InspectionOutcome`, `Feature`, `Occurrence`, `Character`, `ScalarFact`, `Script`, `ScriptSet`, `KeptOccurrences`, `KeptCharacters`, `KeptScalars`, `INSPECTION_FORMAT` and the `INSPECTION_` constants; `review`, `Review`, `InvalidReview`, `ReviewOutcome`, `ReviewClass`, `ReviewReason`, `ReviewRule`, `ReviewLocation`, `ReviewCodePageReadings`, `ReviewScalar`, `ReviewWord`, `ReviewLetter`, `ReviewTags`, `ReviewPossibleBytes`, `KeptReviewLocations`, `KeptReviewScalars`, `KeptReviewLetters` and the `REVIEW_` constants; a policy's `check`, with `Checked` and `CheckMessage`; a policy's `clean`, and `transform`, with `Cleaned`, `Transformed`, `MalformedInput`, `CleaningOutcome`, `Change`, `TransformHistory`, `TransformStep`, `TransformEdit` and the `CLEANING_` constants; `scalar_labels`; a policy's `admit_many`; `EXPERIMENTAL_ABI_VERSION`
  - **Tier.** Experimental, as the calls they make
  - **Tested in.** [Python suite](../../text-policy-ffi/bindings/python/test_text_policy.py)
- JavaScript: a refusal's `findings` and `descriptions`; on what `loadTextPolicy` returns, `inspect`, `review`, `transform` and `scalarLabels`; a policy's `check`, `clean` and `admitMany`; the `INSPECTION_`, `REVIEW_` and `CLEANING_` constants; `EXPERIMENTAL_ABI_VERSION`, `INSPECTION_FORMAT`; the declarations of their results in `text-policy.d.ts`
  - **Tier.** Experimental, as the calls they make
  - **Tested in.** [JS/WASM suite](../../text-policy-ffi/bindings/js/test.mjs)
- `text_policy::transform`: `transform`, `clean`, `Recipe`, `Operation`, `Selector`, `RecipeError`, `RECIPE_PREFIX`, `MAX_OPERATIONS`, `MAX_SCALARS`, `ASCII_PUNCTUATION`, `Transformed`, `Cleaned`, `TransformHistory`, `Step`, `Edit`, `TransformError`; `suggest_cleaning`, `Suggestion`, `Trial`, `Manual`, `InLine`, `MAX_TRIALS`
  - **Tier.** Experimental
  - **Tested in.** [transform_operations.rs](../tests/transform_operations.rs) · [transform_cleanup.rs](../tests/transform_cleanup.rs) · [transform_suggest.rs](../tests/transform_suggest.rs) · [transform_tables.rs](../tests/transform_tables.rs)
- `text_policy::changes`: `changes`, `proposed_changes`, `cleaned_changes`, `Changes`, `Change`, `Precision`, `ChangesError`
  - **Tier.** Experimental
  - **Tested in.** [changes_invariant.rs](../tests/changes_invariant.rs) · [transform_cleanup.rs](../tests/transform_cleanup.rs)
- `text_policy::check`: `check` and `Policy::check`, `Checked`, `CheckMessage`, `CheckChange`, `CheckError`
  - **Tier.** Experimental
  - **Tested in.** [`a_check_gives_what_the_three_steps_give` in check.rs](../src/check.rs)
- `text_policy::field`, one field's check for a validation library: `Field::new`, `policy`, `admit`; `FieldError` (`violations`), `FieldViolation`
  - **Tier.** Experimental, as the check it calls
  - **Tested in.** [`every_policy_field_of_the_shared_table_gives_the_expected_outcome` in field.rs](../src/field.rs)
- Python: the field validator `TextPolicy`, with `FieldRefused`, `FieldViolation` and `format_violation`
  - **Tier.** Experimental, as the check it calls
  - **Tested in.** [Python suite](../../text-policy-ffi/bindings/python/test_text_policy.py)
- JavaScript: the field schema, `standardSchema` on what `loadTextPolicy` returns, with `formatViolation`, `zodTransform`, `valibotTransform` and `bindInputValidity`
  - **Tier.** Experimental, as the check it calls
  - **Tested in.** [JS/WASM suite](../../text-policy-ffi/bindings/js/test.mjs) · [field_validity_browser.test.mjs](../../web/tests/field_validity_browser.test.mjs)
- `Policy::admit_many`
  - **Tier.** Experimental
  - **Tested in.** [admit_many.rs](../tests/admit_many.rs)
- `text_policy::describe`: `Finding::describe`, `describe_retained` and `word_letters`; `scalar_label`, `ScalarLabel`, `odd_letter_label`, `OddLetterLabel`, `DescribeError`, `CONTEXT_GRAPHEMES`, `CONTEXT_SCALARS`
  - **Tier.** Experimental
  - **Tested in.** [diagnostics.rs](../tests/diagnostics.rs) · [evaluation_types.rs](../tests/evaluation_types.rs)
- `Refused::findings` and `checks_not_run`; `Findings`, `Finding`, `Check`, `Checks`
  - **Tier.** Experimental
  - **Tested in.** [diagnostics.rs](../tests/diagnostics.rs)
- `text_policy::catalogue`: `rule`, `preset`, `pack`, `unit`, `check`, `resource`, `review_reason`, `reason`, `reason_id`, `match_kind`, `byte_order_mark`, `byte_order_mark_inside_text`, `attached_after_whitespace`, `explain`, `write_json` and their entry types `RuleText`, `PresetText`, `PackText`, `UnitText`, `CheckText` and `Explanation`. The IDs are stable; the English text is not
  - **Tier.** Integration: every binding and client
  - **Tested in.** [diagnostics.rs](../tests/diagnostics.rs) · [`every_id_has_its_own_entry_in_id_order` in catalogue.rs](../src/catalogue.rs)
- `Edition::unicode()`, the bounded-unicode handle
  - **Tier.** Integration: inspector `anatomy` and debugger
  - **Tested in.** [inspector_cli.rs](../tests/inspector_cli.rs)
- `escape`, the escaped notation of the inspector's reports
  - **Tier.** Integration: inspector output
  - **Tested in.** [conformance.rs](../tests/conformance.rs)
- JavaScript: `wasm`, on what `loadTextPolicy` returns, with the module's `memory`, its raw `exports` and its allocator, `alloc` and `dealloc`, and `simd`, which build loaded, for measurement and tests
  - **Tier.** Integration: outside the compatibility promise
  - **Tested in.** [JS/WASM suite](../../text-policy-ffi/bindings/js/test.mjs)
- `Admission::retained_heap_bytes`, only with the Cargo feature `unstable-retained-heap`
  - **Tier.** Integration: debugger retention budget
  - **Tested in.** [retained_runs.rs](../../text-policy-debugger/tests/retained_runs.rs)

The Python and JavaScript bindings check `tp_abi_version()` when they load the library and refuse one of another major version or an earlier minor version; they take the experimental calls from tier 7 when the library has it, and otherwise raise `UNSUPPORTED` for them while admission keeps working, and before inspecting they check the format tag. A C caller checks `tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR)` itself, then gets the tier-7 table from `tp_experimental_v7()` and, for inspection, compares its `inspection_format`. That check protects struct members; a program that calls a function added in 1.N needs a library of at least 1.N to load at all. The library's exports carry no ELF symbol versions while 1.0 is the only minor version. With the first function a minor version adds, version them, the 1.0 functions under one version node and each later minor's under its own, so that the loader refuses an earlier library by naming the missing version instead of an undefined symbol. The packaged shared library needs only glibc 2.17 or newer on Linux, and there is no static library. [C, Python and WebAssembly](../../text-policy-ffi/README.md)

## What admission guarantees

Each guarantee holds for every policy and input unless the guarantee names presets, and the linked tests check it in the gate (the ICU4X comparison, the behaviour digests in context and the edition matrix only with `scripts/gate.sh --full`).

- An edition's ID, manifest digest, tables and emoji data stay the same in every build that installs it.
  - **Tested in.** [`edition_stability_and_manifest_identity` in properties.rs](../tests/properties.rs) · [`every_installed_edition_digest_hashes_its_domain_and_canonical_manifest` and `edition_manifest_matches_the_independent_vector` in edition_manifest.rs](../tests/edition_manifest.rs) · [`u18_edition_identity_and_digest_parity`, `edition_trait_contracts_and_metadata_for_test_edition`, `script_and_script_set_operations`, `scalar_classes_set_operations_and_u18_flags`, and `edition_emoji_data_availability_matches_feature` in lib.rs](../../bounded-unicode/src/lib.rs) · [`check_producers` and `check_consumers` in the edition matrix](../tests/edition-matrix/run.py), with a second edition installed beside it
- Each operation uses the data of the one installed edition its policy or caller names. An edition the build does not install is refused, never replaced by another. A short form expands only where a person types a policy: under the edition the caller passes to `Policy::parse_or_expand`, and under the newest installed edition in the inspector's `--policy` preset and `--policy-string` options and debugger links.
  - **Tested in.** [`a_pinned_policy_reads_back_and_evaluates_under_its_own_edition` and `an_edition_this_build_does_not_install_is_refused` in edition_identity.rs](../tests/edition_identity.rs) · [`policy_strings_select_policies_and_report_the_pinned_string` in inspector_cli.rs](../tests/inspector_cli.rs) · [`every_installed_edition_resolves_by_id_and_newest_is_last` in editions.rs](../src/editions.rs) · [`check_consumers`, `check_witnesses`, `check_cli`, `check_extension`, `check_debugger` and `check_mismatch` in the edition matrix](../tests/edition-matrix/run.py), with a test-only second edition installed beside, instead of and half beside edition 1
- The pinned Unicode 18.0.0, Emoji 18.0 and CLDR 49 inputs reproduce every generated table byte for byte and match ICU4X on four categories and six binary properties across all 1,112,064 scalars.
  - **Tested in.** [`pinned_unicode_18_inputs_reproduce_policy_tables`, `pinned_unicode_18_inputs_reproduce_unicode_tables`, and `generator_working_directory_is_not_accessible_to_other_users` in generated_reproducibility.rs](../tests/generated_reproducibility.rs) · [`main` in unicode-oracle/src/main.rs](../tools/unicode-oracle/src/main.rs)
- A policy that needs a Cargo feature the build leaves out (`edition-u18`, `emoji-data`, a pack) fails with `BuildError::FeatureDisabled` or `PolicyStringErrorKind::FeatureDisabled`, never with a weaker policy, and an inspection request in a build without `anatomy` fails with `BuildError::FeatureDisabled`.
  - **Tested in.** [`catalogue_identifiers_always_parse_regardless_of_enabled_features`, `disabled_edition_u18_fails_loudly_when_a_policy_names_it`, `emoji_data_feature_gating_is_strict_across_all_construction_paths`, `prose_and_label_presets_enforce_invisibles_emoji_data_dependency`, `pack_features_are_enforced_without_falling_back_to_unknown_id`, `minimal_unrestricted_core_policy_evaluates_and_formats_scalar_refusals`, and `inspection_without_anatomy_fails_as_a_disabled_feature` in feature_flags.rs](../tests/feature_flags.rs) · [`check_cli` in the edition matrix](../tests/edition-matrix/run.py), for a pack and two rules left out of a build with both editions
- Every policy has one pinned string that reads back to the same policy; readers accept only that exact spelling with its checksum, short forms expand to pinned strings, and independent builder calls commute (while `preset`, `reject_repairs` and repeated calls for one subject take effect in order).
  - **Tested in.** [`valid_vectors_read_back_to_their_components_and_write_back_to_their_bytes`, `invalid_vectors_fail_with_their_errors`, `short_forms_expand_to_their_pinned_strings_and_strict_readers_refuse_them`, and `the_label_follows_the_rule_map` in policy_string.rs](../src/policy_string.rs) · [`pinned_strings_round_trip_and_short_forms_expand` and `builder_and_derived_order_independence` in properties.rs](../tests/properties.rs) · [`preset_expansions_are_sorted_repair_valid_and_build_exactly`, `into_builder_replaces_only_what_it_sets`, `independent_settings_commute_and_rules_list_in_id_order`, `an_action_replaces_one_rule_and_the_label_follows_the_rule_map`, `building_needs_a_repertoire_repairable_rules_and_ordered_limits`, `a_zero_minimum_is_a_limit_and_empty_bounds_remove_one`, `limits_up_to_max_policy_int_build_and_round_trip`, and `parsed_pinned_strings_evaluate_like_the_built_policies` in policy_builder.rs](../tests/policy_builder.rs) · [`sha256_matches_fips_180_4_vectors_and_streaming` in edition_manifest.rs](../tests/edition_manifest.rs) · [Independent reader and writer](../spec/vectors/verify_vectors.mjs)
- Adding a writing-system pack never turns a pass into a refusal.
  - **Tested in.** [`pack_union_never_turns_pass_into_refuse` in properties.rs](../tests/properties.rs)
- Under the `prose`, `label` and `source` rule maps, with any repertoire, admitting an accepted text again passes it unchanged with no repairs. Other rule maps need not; [one counterexample](policies.md#admitting-accepted-text-again) is kept as a test.
  - **Tested in.** [`idempotence_for_named_fields_and_custom_counterexample` in properties.rs](../tests/properties.rs)
- Under the `prose`, `label` and `source` rule maps, a text that passes with packs passes unrestricted, with the same output bytes.
  - **Tested in.** [`repertoire_relaxation_and_mode_consistency_for_fields` in properties.rs](../tests/properties.rs) · [`multilingual_display_name_and_prose_corpus` in field_profiles.rs](../tests/field_profiles.rs)
- No rejected rule or repertoire check is satisfied by normalization alone: the candidate is checked before NFC.
  - **Tested in.** [`no_laundering_through_nfc_alone` in properties.rs](../tests/properties.rs)
- Under `prose`, `label` and `source`, accepted texts that the field's declared equivalence treats as the same give byte-identical outputs, and texts it treats as different never do. [Declared field equivalences](../spec/core-1.md#declared-field-equivalences)
  - **Tested in.** [`canonical_completeness_and_soundness_exhaustive_small_scope` and `canonical_completeness_and_soundness_structure_aware_fragments` in properties.rs](../tests/properties.rs)
- The portable `core` vectors give their expected decision, every violation at the failing stage in order with exact counts, and the coalesced repairs.
  - **Tested in.** [`semantic_conformance_suite` in conformance_vectors.rs](../tests/conformance_vectors.rs)
- An input over its cap is not read: the cap counts supplied bytes, two per native UTF-16 code unit, and the library, the C ABI, the Python and JavaScript bindings and `text-inspect` check it before decoding or copying.
  - **Tested in.** [`caps_give_errors_not_encoding_failures` in ingress.rs](../tests/ingress.rs) · [`an_input_over_its_cap_is_not_read_and_one_at_its_cap_is` and `an_input_over_its_cap_is_refused_before_any_byte_of_it_is_read` in ffi_abi.rs](../../text-policy-ffi/tests/ffi_abi.rs) · [Python suite](../../text-policy-ffi/bindings/python/test_text_policy.py) · [JS/WASM suite](../../text-policy-ffi/bindings/js/test.mjs) · [`every_operation_reports_an_input_over_its_cap_as_not_evaluated` in inspector_cli.rs](../tests/inspector_cli.rs)
- Any caps under which a call completes give the same decision, violations, counts, accepted text and repairs; a call that needs more output or storage than its caps returns `OperationError::Capacity` naming that cap, never a result.
  - **Tested in.** [`decision_monotonicity_and_output_stability_across_budgets` in properties.rs](../tests/properties.rs) · [`evaluate_storage_monotonicity_across_all_ingress_encodings` in evaluation_types.rs](../tests/evaluation_types.rs) · [`decision_monotonicity_across_input_output_and_storage_caps` in core_rules.rs](../tests/core_rules.rs) · [`ledger_exhaustion_never_returns_pass` in repair_ledger.rs](../tests/repair_ledger.rs) · [`storage_caps_give_the_complete_result_or_the_capacity_error` in admission.rs](../src/admission.rs)
- Asking for a diagnostic, occurrences, characters or the scalar table never changes a decision, a violation or a count, and never causes a capacity error: a list over its count keeps its exact total and is marked truncated, and a diagnostic longer than the output cap is left out.
  - **Tested in.** [`detail_kept_never_changes_the_result_or_causes_a_capacity_error` in properties.rs](../tests/properties.rs) · [`the_diagnostic_never_alters_the_admission_or_whether_it_completes`, `retained_detail_draws_on_no_storage_and_keeps_exact_totals` and `refused_candidate_is_charged_once_and_omitted_over_the_output_cap` in evaluation_types.rs](../tests/evaluation_types.rs) · [`probe_5_the_diagnostic_needs_no_storage_beyond_admission` in allocation_accounting.rs](../tests/allocation_accounting.rs)
- Mandatory allocations are charged to the storage cap before they are made, and a failed allocation returns `OperationError::AllocationFailed`, never an abort or a partial result, in admission and inspection.
  - **Tested in.** [`probe_1_exhaustive_allocation_failure_sweep_never_aborts`, `probe_1d_inspection_survives_each_allocation_failing`, `probe_6_limit_refusal_after_repairs_stays_within_mandatory_storage`, `probe_8_large_span_sort_oom_and_working_storage_bound`, `probe_9_nfc_scratch_charges_and_bounds_working_storage`, and `probe_10_slice_c_compact_repair_storage_oom_and_tracking` in allocation_accounting.rs](../tests/allocation_accounting.rs) · [`slice_c_storage_monotonicity_multipass_sweep` in repair_ledger.rs](../tests/repair_ledger.rs)
- Replaying the ledger's passes in order over the decoded input rebuilds the accepted text, output changes stay inside repaired ranges, and the replay rejects structurally invalid ledgers. Replay shows reconstruction, not authorization, which needs the policy evaluated again. [Repair replay](../spec/core-1.md#repair-replay)
  - **Tested in.** [`reconstructability_and_edits_only_inside_repairs` in properties.rs](../tests/properties.rs) · [`worked_ledgers_all_eight_through_real_engine`, `overlapping_nfc_common_prefix_surviving_spans_real_engine`, `replay_rejects_all_invalid_ledgers`, and `coalescing_extremes_ten_thousand_cr_and_separated_a_cr` in repair_ledger.rs](../tests/repair_ledger.rs)
- Every violation and repair is located in the original input's units, and each rule's example in the catalogue's Location entry gives its stated range.
  - **Tested in.** [`mandatory_attribution_contracts` in properties.rs](../tests/properties.rs) · [catalogue_locations.rs](../tests/catalogue_locations.rs) · [`location_type_invariants` in locations_and_provenance.rs](../tests/locations_and_provenance.rs) · [`semantic_conformance_suite` in conformance_vectors.rs](../tests/conformance_vectors.rs) · [`rule_conflict_and_limit_refusals_locate_every_violation` and `inspection_counts_and_locates_characters_across_all_ingress_forms` in evaluation_types.rs](../tests/evaluation_types.rs)
- A preset label follows the rule map alone, limit violations are reported in `Unit` order (maxima before minima), and a repair requested for a rule without one is refused.
  - **Tested in.** [`presets_keep_their_label_across_repertoires_limits_and_bom`, `core_min_and_max_limits_follow_unit_order_and_maxima_precede_minima`, and `building_needs_a_repertoire_repairable_rules_and_ordered_limits` in policy_builder.rs](../tests/policy_builder.rs)
- Every rule, pack and preset keeps its matches, ranges, decisions and output on every scalar alone, every assigned scalar between twelve context characters, the catalogue examples and the corpus fixtures, unless the change and its reason are [recorded](../coverage/u18.0r1/behaviour-changes.txt).
  - **Tested in.** [`behaviour_digests` and `behaviour_digests_with_contexts` in behaviour_digests.rs](../tests/behaviour_digests.rs)
- `&str`, UTF-8, UTF-16LE, UTF-16BE and native UTF-16 input give the same decisions and outputs (except that `bom=strip` consumes an initial byte-order mark only on raw-byte inputs, not on already-decoded `&str` or native UTF-16), report malformed input in the input's own units, record a consumed byte-order mark separately, and never treat a cap as an encoding error.
  - **Tested in.** [`ingress_fidelity_across_encodings_and_bom` in properties.rs](../tests/properties.rs) · [`pass_across_all_five_ingress_forms` and `invalid_encoding_refusals_across_utf8_and_utf16` in evaluation_types.rs](../tests/evaluation_types.rs) · [`input_constructors_metadata_and_from_impls`, `decodes_all_five_variants_cleanly`, `core1_malformed_utf16_examples`, `bom_swapped_double_and_text_preservation`, `supplementary_scalar_attributes_to_its_utf16_code_units`, `caps_give_errors_not_encoding_failures`, and `empty_and_bom_only_inputs` in ingress.rs](../tests/ingress.rs) · [`three_ingress_encodings_same_nfc_edit_distinct_attributions` in repair_ledger.rs](../tests/repair_ledger.rs) · [`strip_encoded_signature_handles_raw_bytes_str_double_bom_and_tight_budgets` and `strip_encoded_signature_keeps_original_coordinates` in policy_builder.rs](../tests/policy_builder.rs)
- C, Python and JavaScript reach the same admission through the stable C ABI, version 1.0; the Python and JavaScript bindings agree with Rust on every semantic conformance vector, and every C call that writes text writes all of it or nothing, a diagnostic included, which never replaces the call's own status.
  - **Tested in.** [Rust ABI tests in ffi_abi.rs](../../text-policy-ffi/tests/ffi_abi.rs) · [C11 smoke test in c_smoke.c](../../text-policy-ffi/tests/c_smoke.c) · [Python `ctypes` suite in test_text_policy.py](../../text-policy-ffi/bindings/python/test_text_policy.py) · [JS/WASM suite in test.mjs](../../text-policy-ffi/bindings/js/test.mjs) · [`check_producers` and `check_consumers` in the edition matrix](../tests/edition-matrix/run.py): each of Rust, C, Python and JavaScript loads every other's pinned strings and gives the same records

## Enforced limits

`Options::for_max_input(M)` derives every cap from the longest input an entry point accepts, `M` bytes (`tp_options_for_max_input` in C, `Options.for_max_input` in Python, `Options.forMaxInput` in JavaScript). With `B = min(M, 4,294,967,295)`:

- **Input**
  - **Bounds.** The bytes supplied, two per UTF-16 code unit (a JavaScript string or Python `str` included), checked before anything is read or copied
  - **Default from `for_max_input(M)`.** `B` bytes
  - **At `M` = 512 KiB.** 524,288 bytes
  - **When it is too small.** `InputTooLarge` (`INPUT_TOO_LARGE`): the input was not read
- **Output**
  - **Bounds.** The UTF-8 length of each text the call produces: the decoded text of UTF-16 input, each repaired text and the accepted text
  - **Default from `for_max_input(M)`.** `min(4B, 4,294,967,295)` bytes
  - **At `M` = 512 KiB.** 2 MiB
  - **When it is too small.** `Capacity` with `Resource::Output` (`OUTPUT_CAPACITY`)
- **Mandatory working storage**
  - **Bounds.** The bytes held at once, charged before each allocation
  - **Default from `for_max_input(M)`.** `72B + 65,536` bytes, about 1.5 times the densest need measured
  - **At `M` = 512 KiB.** 36.0625 MiB
  - **When it is too small.** `Capacity` with `Resource::Storage` (`STORAGE_CAPACITY`)
- **Refusal witnesses**
  - **Bounds.** The violations a refusal keeps
  - **Default from `for_max_input(M)`.** The first 64 (`WITNESSES`), each located by at most 16 ranges
  - **When it is too small.** Never an error: the rest are counted in `total` and the counts
- **Inspection detail**
  - **Bounds.** The occurrences, characters and scalar facts an inspection keeps
  - **Default from `for_max_input(M)`.** The counts the `DetailRequest` sets
  - **When it is too small.** Never an error: each list keeps its exact total and is marked truncated

Input and output caps above 4,294,967,295 bytes are clamped to it; the storage cap is not clamped. A cap is not part of a policy, and every error above means no decision was made. [Coordinate ceiling](../spec/core-1.md#coordinate-ceiling) · [`Options` in execution.rs](../src/execution.rs)

- **Charged before allocation:** every buffer the call must hold, at its requested capacity times its element size, before the allocation is made, and released when the buffer is freed. The cap bounds what is held at once, not the total allocated over the call, and it fails only when the call needs more than it gives.
- **What needs storage:** the decoded text of UTF-16 input; each repaired text and the repair ledger, once a repair changes something; the evidence of a repair's structural conflict; normalization scratch whenever `non-nfc` checks a segment holding a combining mark or another scalar NFC can change, even one already in NFC, unless admission passes the segment without running the rules, as it does one mark after a letter the mark cannot compose with; and an inspection's counts and script entries. So unchanged UTF-8 `abc` and `q\u{0301}` pass under `prose` with a storage cap of 0, while the same text as a JavaScript string or Python `str`, which reaches the library as UTF-16, needs storage for its decoded copy, and so does `q\u{0323}\u{0301}`, for the NFC check of its two marks.
- **Retained outside the charge:** a refusal's 64 witnesses, its diagnostic, which is at most the output cap, and an inspection's occurrences, characters and scalar facts. This detail is outside the mandatory working-storage cap and bounded separately by its counts.
- **Distinct scalars for the scalar table:** to give `Inspection::scalars` its lowest scalars and exact distinct total, inspection marks the text's scalars in a set of every code point, 139,264 bytes whatever the text, outside the storage cap. A request with `DetailRequest::scalars(0)`, the default, makes no set.
- **Not counted:** allocator rounding and metadata, the overlap of old and new buffers while one grows, the caller's buffers and the input itself, serialized output such as JSON, copies a binding makes, caches, the runtime's own overhead, such as WebAssembly memory growing in steps, and a stream's fixed state, whose size does not depend on the input, such as the 8 KiB window a UTF-16 stream keeps to locate findings in the original bytes.
- **Diagnostic:** kept only when `Options::with_diagnostic(true)` asks for it, and left out, with the refusal otherwise complete, when it is longer than the output cap. It is the text the failing check saw, never accepted text.
- **Formatting:** `Reason::describe` and `MatchKind::label` can allocate when a result is formatted, outside the allocation-failure guarantee.

[`Violations` and `Stages::diagnostic` in admission.rs](../src/admission.rs) · [`count_scripts` in inspection.rs](../src/inspection.rs) · [`Accounting` in accounting.rs](../src/accounting.rs)

## Failures and deadlines

Every `OperationError` means that no decision was made: publish nothing. `InputTooLarge` means the input was not read; `Capacity` names the output or storage cap that was too small; `AllocationFailed` and `Internal` mean the call stopped. Caps from `for_max_input`, sized for the entry point's longest input, let every measured input complete ([Measured costs](#measured-costs)); smaller caps can fail where larger ones succeed.

The caps bound memory, not time, and a call has no deadline or cancellation of its own. Nothing here promises a wall-clock bound, a fixed resident set size, a fixed heap layout or the same storage accounting in later releases. To enforce a deadline:

1. Run the call where it can be stopped: in a browser or Node.js, in a `Worker` holding the WebAssembly engine; natively, in a child process.
2. Start a timer when the call is sent; on expiry, terminate the worker or kill the process, and treat the field as having no decision.
3. Start a fresh worker or process for the next call.

A thread cannot be stopped from outside; abandoning its result lets the call run to completion, bounded in memory by its caps.

## Measured costs

The worst inputs measured complete inside the default caps. These are measurements of this release, not limits, and another release or machine can measure differently. The check of each measurement fails the gate when a build exceeds that measurement's ceiling; the edition measurement has no ceiling and no check.

- **Densest mandatory storage, UTF-8 at 512 KiB: a tab before every CR**
  - **Result.** 67.5 bytes per input byte: `controls-except-lf` writes a space for each tab, and `line-end-whitespace` then deletes it, two repairs per CR
  - **Ceiling.** The default cap, 72.1 bytes per input byte
  - **Gate check.** `storage_density_at_the_cap`, `--full`
- **Densest mandatory storage, native UTF-16 of the same text**
  - **Result.** 34.5 bytes per input byte
  - **Ceiling.** The default cap, 72.1 bytes per input byte
  - **Gate check.** `storage_density_at_the_cap`, `--full`
- **Peak heap at 512 KiB, `prose` unrestricted**
  - **Result.** 24.2 MiB
  - **Ceiling.** 37 MiB
  - **Gate check.** `worst_case_at_the_cap`, `--full`
- **Peak heap at 512 KiB, `label` with `latin-text`**
  - **Result.** 13.1 MiB
  - **Ceiling.** 20 MiB
  - **Gate check.** `worst_case_at_the_cap`, `--full`
- **Peak heap at 512 KiB, admission with every rule refusing**
  - **Result.** 5.6 MiB
  - **Ceiling.** 9 MiB
  - **Gate check.** `worst_case_at_the_cap`, `--full`
- **Peak heap at 512 KiB, inspection facts**
  - **Result.** 5.6 MiB
  - **Ceiling.** 9 MiB
  - **Gate check.** `worst_case_at_the_cap`, `--full`
- **Worst CPU at 512 KiB, admission with every rule refusing**
  - **Result.** 398 ms
  - **Ceiling.** 600 ms
  - **Gate check.** `worst_case_at_the_cap`, `--full`
- **Browser extension at its 524,288-unit cap: worst WebAssembly memory**
  - **Result.** 28.3 MiB
  - **Ceiling.** 43 MiB
  - **Gate check.** worst-case.mjs, `--full`
- **Browser extension at its 524,288-unit cap: worst CPU in Node.js**
  - **Result.** 642.8 ms
  - **Ceiling.** 2,800 ms
  - **Gate check.** worst-case.mjs, `--full`
- **Browser extension WebAssembly, each edition added to the build**
  - **Result.** +442,187 bytes stripped
  - **Gate check.** None: measured once, with a copy of the edition's tables built in as a second edition
- **Debugger: retained bytes of the costliest run, a CRLF every three bytes in the largest specimen**
  - **Result.** 17.1 MB, so seven fit
  - **Ceiling.** 128 MiB for all retained runs
  - **Gate check.** `held_bytes_cover_what_a_run_keeps`: the runs of five such specimens fit together; `runs_past_the_byte_ceiling_evict_the_oldest`

- **Native workloads:** the 15 adversarial classes of the worst-case suite, each one unit repeated between a fixed prefix and suffix (a run of combining marks, a zero-width space at every position, a space before every CR and others), as UTF-8 under `for_max_input(524_288)` and as native UTF-16 under `for_max_input(1_048_576)`, at 64, 128, 256 and 512 KiB. The entry points are admission with every catalogue rule refusing and keeping its diagnostic, `prose` unrestricted, `label` with `latin-text`, and inspection of every feature keeping four occurrences per feature. A release build for x86-64 Linux. Heap is the peak of live bytes counted by the test's own allocator, the same on every run; CPU is the measuring thread's own time, the best of three runs.
- **Storage density:** the smallest storage cap under which admission completes, found by bisection with `with_storage_bytes`, under the policy that needs the most storage (every repairable rule repairing), divided by the input's own bytes. The native UTF-16 text fills two thirds of its input cap, so its default cap allows more per input byte. Every class, the 15 above and a no-break space or a tab before every CR, completes within the named class's storage per input byte, under that policy and under the three admission entry points. The engine counts storage itself, so one run gives the figure on every machine.
- **Browser extension:** the packaged extension's inspection in Node.js on 14 of the same classes and four of many different characters (70,304 ideographs, Common characters, supplementary code points and combining marks), at one eighth to all of 524,288 UTF-16 units. Memory is the WebAssembly memory size after one inspection on a fresh engine; CPU is the process's, the best of three runs.
- **Debugger:** the bytes `Admission::retained_heap_bytes` counts for one retained result, against the debugger's 128 MiB budget for all retained results.

`scripts/gate.sh --full` runs the checks marked `--full`; the ordinary gate runs the debugger's. [`worst_case_at_the_cap` and `storage_density_at_the_cap` in worst_case.rs](../tests/worst_case.rs) · [worst-case.mjs](../../browser-extension/tests/worst-case.mjs) · [`held_bytes_cover_what_a_run_keeps` in retained_runs.rs](../../text-policy-debugger/tests/retained_runs.rs) · [Resource profiler](../examples/resource_profile.rs)

## Editions over time

A build that does not install a pin's edition refuses the pin, with `FeatureDisabled` when it knows the edition but was built without its feature and `UnsupportedEdition` otherwise, and never reads it under another edition. Only one edition ships, so a packaged build cannot read an old pin under a newer one; an app tests its handling of an unavailable pin with the specification's vectors, and the repository's edition matrix, with a test-only second edition, checks old pins against a newer build in the full gate. [Test it before an upgrade](../../text-policy-ffi/README.md#tell-unavailable-from-invalid) The edition specification gives how long each edition stays installed and how to move stored pins to a newer one. [Support and retirement](../spec/edition-manifest-1.md#support-and-retirement) · [Migration](../spec/edition-manifest-1.md#migration)
