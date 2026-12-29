// Type declarations for text-policy.mjs. The records between the RECORDS markers are written from
// the Python binding's TypedDicts by ../record_types.py; the rest is kept by hand, and test.mjs
// checks that it declares every export and every member of the API object and of a policy.

export declare const ABI_VERSION_MAJOR: 1;
export declare const ABI_VERSION_MINOR: 0;
export declare const EXPERIMENTAL_ABI_VERSION: 7;
export declare const INSPECTION_FORMAT: "inspection-experimental-3";

export declare const STATUS_OK: 0;
export declare const STATUS_INVALID_ARGUMENT: 1;
export declare const STATUS_POLICY_ERROR: 2;
export declare const STATUS_ALLOCATION_FAILED: 3;
export declare const STATUS_BUFFER_TOO_SMALL: 4;
export declare const STATUS_UNSUPPORTED: 5;
export declare const STATUS_INTERNAL_ERROR: 6;
export declare const STATUS_INPUT_TOO_LARGE: 7;
export declare const STATUS_OUTPUT_CAPACITY: 8;
export declare const STATUS_STORAGE_CAPACITY: 9;

export declare const OUTCOME_PASS: "pass";
export declare const OUTCOME_REFUSE: "refuse";

export declare const INSPECTION_COMPLETE: "complete";
export declare const INSPECTION_INVALID_ENCODING: "invalid_encoding";

export declare const CLEANING_COMPLETE: "complete";
export declare const CLEANING_INVALID_ENCODING: "invalid_encoding";

export declare const REVIEW_CLEAR: "clear";
export declare const REVIEW_ATTENTION: "attention";
export declare const REVIEW_INVALID_ENCODING: "invalid";

export declare const ENCODING_UTF8: 1;
export declare const ENCODING_UTF16_NATIVE: 2;
export declare const ENCODING_UTF16_LE: 3;
export declare const ENCODING_UTF16_BE: 4;

export declare const POLICY_ERROR_INVALID_SYNTAX: 1;
export declare const POLICY_ERROR_UNSUPPORTED_VERSION: 2;
export declare const POLICY_ERROR_UNSUPPORTED_EDITION: 3;
export declare const POLICY_ERROR_UNKNOWN_ID: 4;
export declare const POLICY_ERROR_DUPLICATE: 5;
export declare const POLICY_ERROR_REDUNDANT_SETTING: 6;
export declare const POLICY_ERROR_NONCANONICAL: 7;
export declare const POLICY_ERROR_CHECKSUM_MISMATCH: 8;
export declare const POLICY_ERROR_UNEXPECTED_CHECKSUM: 9;
export declare const POLICY_ERROR_NO_REPAIR: 10;
export declare const POLICY_ERROR_CONFLICTING_LIMITS: 11;
export declare const POLICY_ERROR_INTEGER_OUT_OF_RANGE: 12;
export declare const POLICY_ERROR_FEATURE_DISABLED: 13;
export declare const POLICY_ERROR_INVALID_REPERTOIRE_SCALAR: 14;

/** One of the STATUS_ constants. */
export type Status = 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9;
/** One of the POLICY_ERROR_ constants. */
export type PolicyErrorKind = 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14;

// BEGIN RECORDS: written by record_types.py from text_policy.py; do not edit by hand.
export type Unit = "bytes" | "scalars" | "utf16" | "graphemes";
/** A text's lengths: UTF-8 bytes, extended grapheme clusters, scalars and UTF-16 code units. */
export interface Counts {
  bytes: number;
  graphemes: number;
  scalars: number;
  utf16_units: number;
}
/** The input's form: the byte-order mark `bom="strip"` removed, if any, the encoding read, and the unit of every range into the input. */
export interface Ingress {
  consumed_signature: number[] | null;
  encoding: "utf-8" | "utf-16le" | "utf-16be" | "utf-16";
  offset_unit: "bytes" | "utf16_units" | "code_points";
}
/** The range `span`, `[start, end]`. */
export interface ExactLocation {
  kind: "exact";
  span: number[];
}
/** Two or more exact ranges, ascending, with gaps between them. */
export interface DisjointLocation {
  kind: "disjoint";
  spans: number[][];
}
/** A conservative range covering everything that contributed. */
export interface CoveringLocation {
  kind: "covering";
  span: number[];
}
/** The whole field, as for a length limit. */
export interface WholeFieldLocation {
  kind: "whole_field";
}
export type Location = ExactLocation | DisjointLocation | CoveringLocation | WholeFieldLocation;
export type Source = ExactLocation | DisjointLocation | CoveringLocation;
/** One coalesced edit of a repair pass. `before` counts UTF-8 bytes of the pass's input, and `surviving` is the range of the accepted text the replacement survives in, when it is one. */
export interface Repair {
  before: number[];
  replacement: string;
  rule: string;
  source: Source;
  surviving: number[] | null;
}
/** What a rule or the repertoire found. `scalar` and `name` name one scalar; `name` otherwise describes the match. `classes` comes with kind `scalar`, `tag` with `styled_compatibility`. */
export interface Match {
  classes?: string[];
  kind: "scalar" | "styled_compatibility" | "tag_payload" | "emoji" | "non_nfc" | "crlf" | "cr" | "hard_break" | "line_end_whitespace" | "outer_whitespace" | "repeated_spaces" | "outside_repertoire" | "unsupported_spelling" | "invalid_mark_sequence" | "excessive_marks" | "blank_field" | "ideographic_space_context" | "mixed_script_word" | "repeated_word_break" | "mark_after_joiner" | "virama_joiner_pair" | "chillu_non_joiner" | "virama_zero_width_space" | "ol_chiki_non_joiner" | "sinhala_vowel_sign_non_joiner";
  name: string;
  scalar?: number;
  tag?: "<font>" | "<super>" | "<sub>" | "<circle>" | "<square>" | "<compat>";
}
/** A rejected rule matched. */
export interface RuleReason {
  kind: "rule";
  match: Match;
  rule: string;
}
/** A character outside the repertoire. */
export interface RepertoireReason {
  kind: "repertoire";
  match: Match;
}
/** A repair would change grapheme boundaries, or its rule still matches the repaired value. */
export interface RepairConflictReason {
  cause: "changes_grapheme_segmentation" | "still_matches";
  kind: "repair_conflict";
  rule: string;
}
/** The repaired value's length `actual` is outside the policy's `bound`. */
export interface LimitReason {
  actual: number;
  bound: number;
  direction: "max" | "min";
  kind: "limit";
  unit: Unit;
}
/** The input is malformed in its encoding at the location. */
export interface InvalidEncodingReason {
  error: "invalid_utf8" | "unpaired_high_surrogate" | "unpaired_low_surrogate" | "odd_utf16_byte_length";
  kind: "invalid_encoding";
}
export type Reason = RuleReason | RepertoireReason | RepairConflictReason | LimitReason | InvalidEncodingReason;
/** The stage that failed: the input's encoding, the candidate or the output. */
export interface CheckStage {
  stage: "ingress" | "candidate" | "output";
}
/** A repair pass that failed. */
export interface RepairStage {
  rule: string;
  stage: "repair";
}
export type Stage = CheckStage | RepairStage;
export interface RuleSubject {
  kind: "rule";
  rule: string;
}
export interface RepertoireSubject {
  kind: "repertoire";
}
export interface LimitSubject {
  direction: "max" | "min";
  kind: "limit";
  unit: Unit;
}
export interface EncodingSubject {
  kind: "encoding";
}
export type Subject = RuleSubject | RepertoireSubject | LimitSubject | EncodingSubject;
/** The exact number of violations of one subject. */
export interface SubjectCount {
  count: number;
  subject: Subject;
}
/** One violation: the stage, where it is and why. */
export interface Violation {
  at: Stage;
  location: Location;
  reason: Reason;
}
/** The refused text at the failing stage: evidence for a reviewer, never accepted text. */
export interface Diagnostic {
  at: Stage;
  text: string;
}
/** An inspection feature with a nonzero count. */
export interface Feature {
  count: number;
  feature: string;
}
/** Where an inspection feature occurs; `match` is None for an exemption. */
export interface Occurrence {
  feature: string;
  location: ExactLocation;
  match: Match | null;
}
/** A scalar with one of the classes a match can name. */
export interface Character {
  classes: string[];
  location: ExactLocation;
  name: string;
  scalar: number;
}
/** The facts of one distinct scalar; `script_set` indexes `Inspection.scripts`. */
export interface ScalarFact {
  category: string;
  scalar: number;
  script_set: number | null;
  white_space: boolean;
}
export interface Script {
  code: string;
  name: string;
}
/** The scalars counted under one Script_Extensions value. */
export interface ScriptSet {
  scalars: number;
  scripts: Script[];
}
/** The occurrences an inspection kept, with how many there are in all. */
export interface KeptOccurrences {
  items: Occurrence[];
  total: number;
  truncated: boolean;
}
/** The characters an inspection kept, with how many there are in all. */
export interface KeptCharacters {
  items: Character[];
  total: number;
  truncated: boolean;
}
/** The distinct scalars an inspection kept, with how many there are in all. */
export interface KeptScalars {
  items: ScalarFact[];
  total: number;
  truncated: boolean;
}
/** One scalar of a review location, with its Unicode name. */
export interface ReviewScalar {
  name: string | null;
  scalar: number;
}
/** The scalars of a review location that a review kept, with how many there are in all. */
export interface KeptReviewScalars {
  items: ReviewScalar[];
  total: number;
  truncated: boolean;
}
/** A letter of a mixed-script word outside the script most of its letters share. */
export interface ReviewLetter {
  name: string | null;
  scalar: number;
  scripts: Script[];
  span: number[];
}
/** The odd letters of a word that a review kept, with how many there are in all. */
export interface KeptReviewLetters {
  items: ReviewLetter[];
  total: number;
  truncated: boolean;
}
/** A mixed-script word: the script most of its letters share, and its odd letters. */
export interface ReviewWord {
  majority: Script | null;
  odd: KeptReviewLetters;
}
/** Windows-1252 and code page 850 readings for a C1 control character (U+0080..=U+009F). */
export interface ReviewCodePageReadings {
  cp850: ReviewScalar | null;
  windows_1252: ReviewScalar | null;
}
/** Unexplained variation selectors read as bytes: a possibility, not a claim. */
export interface ReviewPossibleBytes {
  bytes: string;
  length: number;
  text: string | null;
}
/** A run of tag characters decoded: hidden text, for a reader of the review, never for a model. */
export interface ReviewTags {
  length: number;
  text: string;
  truncated: boolean;
}
export interface ReviewLocation {
  class: number;
  code_page_readings: ReviewCodePageReadings | null;
  column: number;
  line: number;
  possible_bytes: ReviewPossibleBytes | null;
  reason: string;
  rules: string[];
  scalars: KeptReviewScalars;
  secondary: string[];
  span: number[];
  tags: ReviewTags | null;
  word: ReviewWord | null;
}
/** The locations a review kept, best-ranked first, with how many there are in all. */
export interface KeptReviewLocations {
  items: ReviewLocation[];
  total: number;
  truncated: boolean;
}
export interface ReviewClass {
  class: number;
  id: string;
  locations: number;
  warning: boolean;
}
export interface ReviewReason {
  class: number;
  label: string;
  locations: number;
  reason: string;
}
/** One contiguous 1-based inclusive range of lines departing from a layout convention. */
export interface ReviewLayoutDeparture {
  end_line: number;
  start_line: number;
}
/** The first contiguous departing line ranges, with the exact total of departing lines. */
export interface KeptReviewLayoutDepartures {
  items: ReviewLayoutDeparture[];
  total: number;
  truncated: boolean;
}
/** Summary of one repetitive layout convention, with exact counts and kept departures. */
export interface ReviewLayoutConvention {
  departures: KeptReviewLayoutDepartures;
  kind: "crlf-line-endings" | "structural-tabs" | "repeated-spaces";
  label: string;
  locations: number;
  matching_lines: number;
  reason: string;
  total_lines: number;
  uniform: boolean;
}
/** A rule's raw matches in a review, several of which can fall on one location. */
export interface ReviewRule {
  matches: number;
  rule: string;
}
/** Inclusive bounds on one unit, counted on the accepted text; a bound left out is open. */
export interface Bounds {
  max?: number;
  min?: number;
}
/** What a policy is made of, as `Policy.settings` gives it and `Policy.build` takes it. */
export interface PolicySettings {
  actions: Record<string, "reject" | "repair">;
  bom: "text" | "strip";
  edition: string;
  limits: Partial<Record<Unit, Bounds>>;
  repertoire: "any" | string[];
}
/** One reason of a finding: its catalogue ID, which `explain` takes, and the record's reason. */
export interface FindingReason {
  id: string;
  reason: Reason;
}
/** The character a repair would remove or replace, where that would change how the characters around it combine. */
export interface EditedCharacter {
  location: Location;
  name: string;
  scalar: number;
}
/** Experimental: everything a refusal found at one location. `reasons` lists the primary, in catalogue order, first; `scalar` and `name` give the first character any reason matched, else the character a repair conflict would edit, and only without one does `name` say what the primary reason matched; `edited` names the character a repair would edit, while `location` gives the neighbors it affects. */
export interface Finding {
  edited: EditedCharacter | null;
  location: Location;
  name: string | null;
  reasons: FindingReason[];
  scalar: number | null;
}
/** Experimental: a refusal's kept violations, one finding per location (`items`), and the checks of the policy the refusal left unrun (`checks_not_run`: `"repairs"`, `"rules"`, `"normalization"`, `"limits"`). `ingress` is the refusal's, naming the unit of every range. `total` and `truncated` are the refusal's violations. */
export interface Findings {
  at: Stage;
  checks_not_run: string[];
  ingress: Ingress;
  items: Finding[];
  total: number;
  truncated: boolean;
}
/** Experimental: one net change of a transform or cleaning. `original` is the range of the input it replaced, counted as an admission counts the input, and `output` the range of the result its `replacement` fills, in code points (UTF-16 code units in JavaScript); `removed` is the input text it replaced. `operations` are the positions in the recipe, and `rules` the admission repairs, that contributed. `precision` is `exact` for one edit, `composed` for overlapping edits of several steps, and `coarse` for the text from the first difference to the last when the precise list did not fit the storage cap. `may_stand_for_character` is present, and true, when the change removed control characters inside a line that may have stood for a character, such as END OF TEXT for a `]` or a tab between columns. */
export interface Change {
  may_stand_for_character?: boolean;
  operations: number[];
  original: number[];
  output: number[];
  precision: "exact" | "composed" | "coarse";
  removed: string;
  replacement: string;
  rules: string[];
}
/** Experimental: one finding of a refusal from `Policy.check`, for the person who typed the value: `text`, its words completing a sentence whose subject is the field, followed by the text before it on its line (`Refused.descriptions` gives the words alone); `next_step`, the catalogue's next step; `id`, the primary reason's catalogue ID to key translations by; and `span`, where it is, counted as `admit` counts the input (a disjoint location as its covering range), or None for the whole field. */
export interface CheckMessage {
  id: string;
  next_step: string;
  span: number[] | null;
  text: string;
}
/** Experimental: one finding of a refusal from a field validator (`TextPolicy` in Python, `standardSchema` in JavaScript), in the form every binding's adapter gives it: `id`, the catalogue ID of the primary reason (or `input-too-large` for a value over the input cap); `message`, its words completing a sentence whose subject is the field; `next_step`, what the person can do; `line` and `column`, from 1, where it starts (a line feed ends a line, and a column counts code points); `bytes`, its range in UTF-8 bytes of the value; and `span`, the same range counted as `admit` counts the input. The last four are None (null) for the whole field, as for a length limit. */
export interface FieldViolation {
  bytes: number[] | null;
  column: number | null;
  id: string;
  line: number | null;
  message: string;
  next_step: string;
  span: number[] | null;
}
/** Experimental: one edit of a recipe operation. `before` is the range it replaced in the text the operation was given, and `after` where its `replacement` lies in the text it made, both in UTF-8 bytes of those texts. */
export interface TransformEdit {
  after: number[];
  before: number[];
  replacement: string;
}
/** Experimental: what one recipe operation changed: its position (`index`), its text form (`operation`) and its edits in position order, none when it changed nothing. */
export interface TransformStep {
  edits: TransformEdit[];
  index: number;
  operation: string;
}
/** Experimental: what each operation of the recipe, given in its text form, changed, in the order they ran. */
export interface TransformHistory {
  recipe: string;
  steps: TransformStep[];
}
/** A check a refusal can leave unrun. */
export interface CatalogueCheck {
  explanation: string;
  id: string;
  title: string;
}
export interface CatalogueEdition {
  digest: string;
  id: string;
}
export interface CataloguePack {
  description: string;
  id: string;
  short_label: string;
  summary: string;
  title: string;
}
/** A preset, its byte-order-mark handling and the action it sets for each rule. */
export interface CataloguePreset {
  bom: "text" | "strip";
  description: string;
  id: string;
  rules: Record<string, "reject" | "repair">;
  summary: string;
  title: string;
}
/** A reason that is not a rule, keyed `kind:member`, such as `limit:max`. `noun` names what was found inside a sentence ("a character this field does not accept"), and `found` completes a sentence whose subject is the field ("is longer than this field allows"). */
export interface CatalogueReason {
  explanation: string;
  found: string;
  id: string;
  next_step: string;
  noun: string;
}
export interface CatalogueReviewReason {
  class: number;
  explanation: string;
  found: string;
  id: string;
  label: string;
  next_step: string;
  noun: string;
}
/** A rule: `summary` is its one-line explanation, `next_step` what to do about a finding, and `noun` and `found` its phrases, as for `CatalogueReason`. */
export interface CatalogueRule {
  can_repair: boolean;
  content_label?: string;
  description: string;
  found: string;
  id: string;
  next_step: string;
  noun: string;
  repair_effect?: string;
  summary: string;
  title: string;
}
export interface CatalogueUnit {
  explanation: string;
  id: string;
  title: string;
}
/** The shared catalogue, as `catalogue()` returns it. The English text can change in any release; key translations by the IDs. */
export interface Catalogue {
  checks: CatalogueCheck[];
  editions: CatalogueEdition[];
  packs: CataloguePack[];
  presets: CataloguePreset[];
  reasons: CatalogueReason[];
  review_reasons: CatalogueReviewReason[];
  rules: CatalogueRule[];
  units: CatalogueUnit[];
}
// END RECORDS

/**
 * The first items of a list, in order, with how many there are in all, as a refusal's
 * violations: `total` counts all of them, and `truncated` is true when some are left out.
 * `JSON.stringify` gives the record's form, `{ items, total, truncated }`.
 */
export interface KeptList<T> extends Array<T> {
  readonly total: number;
  readonly truncated: boolean;
}

/** A pass: the accepted text, its counts, the input's form and every repair. */
export interface Pass {
  outcome: typeof OUTCOME_PASS;
  text: string;
  counts: Counts;
  ingress: Ingress;
  repairs: Repair[];
}

/**
 * A refusal: the stage that failed, the count of each subject, the input's form and units and the
 * first violations, and, experimental, the violations grouped by location with the checks left
 * unrun (`findings`, null when the module lacks experimental tier `EXPERIMENTAL_ABI_VERSION`), and
 * each finding in words for the person who typed the text (`descriptions`, null with `findings`).
 */
export interface Refusal {
  outcome: typeof OUTCOME_REFUSE;
  at: Stage;
  counts: SubjectCount[];
  ingress: Ingress;
  violations: KeptList<Violation>;
  diagnostic: Diagnostic | null;
  findings: Findings | null;
  /**
   * One per item of `findings`, in order: words from the refusal alone that complete a sentence
   * whose subject is the field, as in `` `Your display name ${description}.` ``, such as "contains
   * an invisible character (U+200B ZERO WIDTH SPACE)". `policy.check`, which has the input, adds
   * the text before each finding.
   */
  descriptions: string[] | null;
}

export type Admission = Pass | Refusal;

/** Experimental: what a text contains under one edition. */
export interface Inspection {
  outcome: typeof INSPECTION_COMPLETE;
  characters: KeptCharacters;
  counts: Counts;
  features: Feature[];
  format: string;
  ingress: Ingress;
  occurrences: KeptOccurrences;
  scalars: KeptScalars | null;
  scripts: ScriptSet[];
}

/**
 * Experimental: an input malformed in its encoding, so nothing was counted. `ingress` names the
 * input's form and the unit `location` counts.
 */
export interface InvalidEncoding {
  outcome: typeof INSPECTION_INVALID_ENCODING;
  error: InvalidEncodingReason["error"];
  format: string;
  ingress: Ingress;
  location: ExactLocation;
}

/**
 * Experimental: what a recipe made of a text. `proposed` is no accepted text; `changes` lists
 * what changed from the input to it, and `history` what each operation changed. `ingress` names
 * the input's form and the unit each change's `original` counts.
 */
export interface Transformed {
  outcome: typeof CLEANING_COMPLETE;
  proposed: string;
  changes: Change[];
  history: TransformHistory;
  ingress: Ingress;
}

/**
 * Experimental: what a form shows for a value, from `policy.check`. `text` is the accepted text of
 * a pass and null for a refusal; `messages` gives a refusal's findings, each with its words (a
 * description followed by the text before the finding), next step, reason ID and span in UTF-16
 * code units of a string; `checks_not_run` the checks a refusal never reached; `changes` what a
 * pass changed, as an empty-recipe cleaning gives it; and `ingress` the input's form and units.
 */
export interface Checked {
  accepted: boolean;
  text: string | null;
  messages: CheckMessage[];
  checks_not_run: string[];
  changes: Change[];
  ingress: Ingress;
}

/**
 * Experimental: what a recipe made of a text and the policy's admission of all of it. Only a
 * pass's `text` is accepted text; the admission's ranges count code units of `proposed`, as its
 * `ingress` says. `changes` runs from the input to the accepted text, and is null for a refusal;
 * `ingress` names the input's form and the unit each change's `original` counts.
 */
export interface Cleaned {
  outcome: typeof CLEANING_COMPLETE;
  proposed: string;
  admission: Admission;
  changes: Change[] | null;
  history: TransformHistory;
  ingress: Ingress;
}

/**
 * Experimental: an input malformed in its encoding, so no recipe ran. `ingress` names the input's
 * form and the unit `location` counts.
 */
export interface MalformedInput {
  outcome: typeof CLEANING_INVALID_ENCODING;
  error: InvalidEncodingReason["error"];
  ingress: Ingress;
  location: ExactLocation;
}

/** Experimental: a completed `review` review. */
export interface Review {
  classes: ReviewClass[];
  classification: "review@1";
  counts: Counts;
  edition: { digest: string; id: string };
  format: string;
  ingress: Ingress;
  layout_conventions: ReviewLayoutConvention[];
  locations: KeptReviewLocations;
  medium: "file" | "string";
  outcome: "clear" | "attention";
  reasons: ReviewReason[];
  rules: ReviewRule[];
  warnings: number;
}

/** Experimental: a review of an input malformed in its encoding, so nothing was classified. */
export interface InvalidReview {
  classification: "review@1";
  edition: { digest: string; id: string };
  error: InvalidEncodingReason["error"];
  format: string;
  ingress: Ingress;
  limit: null;
  location: ExactLocation;
  medium: "file" | "string";
  outcome: "invalid";
}

/** `"utf-8"`, `"utf-16le"`, `"utf-16be"` or `"utf-16"` (native code units), or an ENCODING_ constant. */
export type EncodingName = Ingress["encoding"] | 1 | 2 | 3 | 4;

/** Bytes: a `Uint8Array` or an `ArrayBuffer`. */
export type Bytes = Uint8Array | ArrayBuffer;

/** A non-negative safe integer or a BigInt up to 2^64 - 1. */
export type U64 = number | bigint;

/** A failed call. */
export declare class TextPolicyError extends Error {
  constructor(status: Status, message: string, kind?: PolicyErrorKind | null, span?: [number, number] | null);
  readonly name: "TextPolicyError";
  /** One of the STATUS_ constants. */
  readonly status: Status;
  /** The constant's name, such as `"STATUS_INPUT_TOO_LARGE"`; `tp[error.statusName] === error.status`. */
  readonly statusName: string | null;
  /** For a refused policy string, what is wrong with it; null otherwise. */
  readonly kind: PolicyErrorKind | null;
  /** The kind's constant name, such as `"POLICY_ERROR_UNSUPPORTED_EDITION"`; `tp[error.kindName] === error.kind`. */
  readonly kindName: string | null;
  /** For a refused policy string, the `[start, end]` byte range that shows the defect. */
  readonly span: [number, number] | null;
  /** The edition a refused pin names (every kind but INVALID_SYNTAX, UNSUPPORTED_VERSION and CHECKSUM_MISMATCH), or one a call was given that the module does not install. */
  readonly requestedEdition: string | null;
  /** The installed edition IDs, beside `requestedEdition`. */
  readonly installedEditions: string[] | null;
  /** For a cap that stopped a call, the resource that ran out; null otherwise. */
  readonly resource: "input" | "output" | "storage" | null;
  /** For a cap that stopped a call, its configured maximum in `unit`. */
  readonly limit: number | bigint | null;
  /** For a cap that stopped a call, the size it needed in `unit`: exact when `actualExact`, else a lower bound. */
  readonly actual: number | bigint | null;
  readonly actualExact: boolean | null;
  /** `"bytes"`, or `"utf16_units"` for options from `policy.optionsForText`. */
  readonly unit: "bytes" | "utf16_units" | null;
  /** Whether a refused pin is unavailable in this module rather than invalid. */
  isUnavailable(): boolean;
}

/** Caps for one call, in bytes. */
export declare class Options {
  constructor(fields?: { inputBytes?: U64; outputBytes?: U64; storageBytes?: U64 });
  inputBytes: U64;
  outputBytes: U64;
  storageBytes: U64;
}

/** The members `Policy.build` takes; `policy.settings()` gives them back. */
export interface BuildSettings {
  edition: string;
  /** `"any"`, the default, or one or more pack IDs. */
  repertoire?: "any" | string[];
  preset?: string;
  /**
   * Turn repairing rules that delete default-ignorable or format (`Cf`) characters
   * (`direction-marks`, `paste-debris`, `soft-hyphens`, `word-joiners`)
   * into `"reject"` before `actions` runs.
   */
  refuseHiddenDeletions?: boolean;
  actions?: Record<string, "reject" | "repair" | "permit">;
  limits?: Partial<Record<Unit, { min?: U64 | null; max?: U64 | null }>>;
  bom?: "text" | "strip";
}

/** An immutable policy. Free it with `dispose()`, or declare it with `using`. */
export interface Policy {
  /** The pinned `tp1:` string. */
  policyString(): string;
  /** Whether `other` is a policy with the same pinned string. */
  equals(other: Policy): boolean;
  /** What the policy is made of, as `Policy.build` takes it. */
  settings(): PolicySettings;
  /** The same settings under another installed edition, as a new policy. */
  withEdition(edition: string): Policy;
  admit(input: string | Bytes, options: Options, args?: { encoding?: EncodingName; diagnostic?: boolean }): Admission;
  /** Experimental: admit each value as `admit` does, in one call: its result, or the error `admit` throws for it. */
  admitMany(
    values: ReadonlyArray<string | Bytes>,
    options: Options,
    args?: { encoding?: EncodingName; diagnostic?: boolean },
  ): Array<Admission | TextPolicyError>;
  /** Experimental: admit, and give the decision, the accepted text, the words and the changes. */
  check(input: string | Bytes, options: Options, args?: { encoding?: EncodingName }): Checked;
  /** Experimental: run a recipe, given in its text form, then admit the proposed text. */
  clean(recipe: string, input: string | Bytes, options: Options, args?: { encoding?: EncodingName }): Cleaned | MalformedInput;
  /** The caps for inputs of up to `maxInputBytes` bytes under this policy. */
  optionsForInput(maxInputBytes: U64): Options;
  /** The caps for strings of up to `maxUnits` UTF-16 code units, `value.length`. */
  optionsForText(maxUnits: U64): Options;
  dispose(): void;
  [Symbol.dispose](): void;
}

/** The API object `loadTextPolicy` returns: every constant, and these. */
export interface TextPolicy {
  ABI_VERSION_MAJOR: typeof ABI_VERSION_MAJOR;
  ABI_VERSION_MINOR: typeof ABI_VERSION_MINOR;
  EXPERIMENTAL_ABI_VERSION: typeof EXPERIMENTAL_ABI_VERSION;
  INSPECTION_FORMAT: typeof INSPECTION_FORMAT;
  STATUS_OK: typeof STATUS_OK;
  STATUS_INVALID_ARGUMENT: typeof STATUS_INVALID_ARGUMENT;
  STATUS_POLICY_ERROR: typeof STATUS_POLICY_ERROR;
  STATUS_ALLOCATION_FAILED: typeof STATUS_ALLOCATION_FAILED;
  STATUS_BUFFER_TOO_SMALL: typeof STATUS_BUFFER_TOO_SMALL;
  STATUS_UNSUPPORTED: typeof STATUS_UNSUPPORTED;
  STATUS_INTERNAL_ERROR: typeof STATUS_INTERNAL_ERROR;
  STATUS_INPUT_TOO_LARGE: typeof STATUS_INPUT_TOO_LARGE;
  STATUS_OUTPUT_CAPACITY: typeof STATUS_OUTPUT_CAPACITY;
  STATUS_STORAGE_CAPACITY: typeof STATUS_STORAGE_CAPACITY;
  OUTCOME_PASS: typeof OUTCOME_PASS;
  OUTCOME_REFUSE: typeof OUTCOME_REFUSE;
  INSPECTION_COMPLETE: typeof INSPECTION_COMPLETE;
  INSPECTION_INVALID_ENCODING: typeof INSPECTION_INVALID_ENCODING;
  CLEANING_COMPLETE: typeof CLEANING_COMPLETE;
  CLEANING_INVALID_ENCODING: typeof CLEANING_INVALID_ENCODING;
  REVIEW_CLEAR: typeof REVIEW_CLEAR;
  REVIEW_ATTENTION: typeof REVIEW_ATTENTION;
  REVIEW_INVALID_ENCODING: typeof REVIEW_INVALID_ENCODING;
  ENCODING_UTF8: typeof ENCODING_UTF8;
  ENCODING_UTF16_NATIVE: typeof ENCODING_UTF16_NATIVE;
  ENCODING_UTF16_LE: typeof ENCODING_UTF16_LE;
  ENCODING_UTF16_BE: typeof ENCODING_UTF16_BE;
  POLICY_ERROR_INVALID_SYNTAX: typeof POLICY_ERROR_INVALID_SYNTAX;
  POLICY_ERROR_UNSUPPORTED_VERSION: typeof POLICY_ERROR_UNSUPPORTED_VERSION;
  POLICY_ERROR_UNSUPPORTED_EDITION: typeof POLICY_ERROR_UNSUPPORTED_EDITION;
  POLICY_ERROR_UNKNOWN_ID: typeof POLICY_ERROR_UNKNOWN_ID;
  POLICY_ERROR_DUPLICATE: typeof POLICY_ERROR_DUPLICATE;
  POLICY_ERROR_REDUNDANT_SETTING: typeof POLICY_ERROR_REDUNDANT_SETTING;
  POLICY_ERROR_NONCANONICAL: typeof POLICY_ERROR_NONCANONICAL;
  POLICY_ERROR_CHECKSUM_MISMATCH: typeof POLICY_ERROR_CHECKSUM_MISMATCH;
  POLICY_ERROR_UNEXPECTED_CHECKSUM: typeof POLICY_ERROR_UNEXPECTED_CHECKSUM;
  POLICY_ERROR_NO_REPAIR: typeof POLICY_ERROR_NO_REPAIR;
  POLICY_ERROR_CONFLICTING_LIMITS: typeof POLICY_ERROR_CONFLICTING_LIMITS;
  POLICY_ERROR_INTEGER_OUT_OF_RANGE: typeof POLICY_ERROR_INTEGER_OUT_OF_RANGE;
  POLICY_ERROR_FEATURE_DISABLED: typeof POLICY_ERROR_FEATURE_DISABLED;
  POLICY_ERROR_INVALID_REPERTOIRE_SCALAR: typeof POLICY_ERROR_INVALID_REPERTOIRE_SCALAR;
  TextPolicyError: typeof TextPolicyError;
  Options: typeof Options & {
    /** The default caps for inputs up to `maxInputBytes` bytes. */
    forMaxInput(maxInputBytes: U64): Options;
  };
  Policy: {
    parse(pinned: string | Bytes): Policy;
    build(settings: BuildSettings): Policy;
  };
  /** Experimental: a field's pinned policy as a Standard Schema v1 validator; `maxInput` counts UTF-16 units. */
  standardSchema(pinned: string, options: { maxInput: U64 }): FieldSchema;
  editions(): { id: string; digest: string }[];
  /** The shared catalogue: names, explanations and next steps, keyed by stable IDs. */
  catalogue(): Catalogue;
  /** A rule's or reason's explanation and next step, or null for an ID the module does not know. */
  explain(id: string): { explanation: string; nextStep: string } | null;
  /** Each code point of `text` as `U+XXXX NAME`, named under the installed `edition`. */
  scalarLabels(edition: string, text: string): string[];
  inspect(
    edition: string,
    input: string | Bytes,
    options: Options,
    request?: {
      encoding?: EncodingName;
      rules?: string[] | null;
      packs?: boolean;
      occurrences?: number;
      occurrencesPerFeature?: number;
      characters?: number;
      skipPlainWhitespace?: boolean;
      scalars?: number;
    },
  ): Inspection | InvalidEncoding;
  review(
    edition: string,
    input: string | Bytes,
    options: Options,
    request?: { encoding?: EncodingName; medium?: "file" | "string"; shown?: number },
  ): Review | InvalidReview;
  /** Experimental: run a recipe, given in its text form, with no policy. */
  transform(recipe: string, input: string | Bytes, options: Options, args?: { encoding?: EncodingName }): Transformed | MalformedInput;
  /** The module's memory, raw exports and allocator, for measurement and tests only. */
  wasm: {
    /** Which module loaded: true for the WebAssembly SIMD build, false for the baseline build, null when the caller supplied the module. */
    simd: boolean | null;
    memory: WebAssembly.Memory;
    exports: WebAssembly.Exports;
    alloc(size: number): number;
    dealloc(ptr: number, size: number): void;
  };
}

/** One issue of a field schema: the violation in the form `formatViolation` writes, and the violation itself (absent for a value that is not a string). */
export interface FieldIssue {
  readonly message: string;
  readonly path?: undefined;
  readonly violation?: FieldViolation;
}

/** A Standard Schema v1 result: the accepted text, or one issue per finding. */
export type FieldResult = { readonly value: string; readonly issues?: undefined } | { readonly issues: readonly FieldIssue[] };

/** Experimental: a field's pinned policy as a Standard Schema v1 validator, from `standardSchema`. */
export interface FieldSchema {
  readonly "~standard": {
    readonly version: 1;
    readonly vendor: "text-policy";
    validate(value: unknown): FieldResult;
    readonly types?: { readonly input: string; readonly output: string };
  };
  readonly policy: Policy;
  dispose(): void;
}

/** Experimental: `LINE:COLUMN (bytes START-END): MESSAGE [ID]`, or `MESSAGE [ID]` for the whole field. */
export declare function formatViolation(violation: FieldViolation): string;

/** Experimental: `z.string().transform(zodTransform(schema))` in Zod 4: the accepted text, or each violation as a custom issue. */
export declare function zodTransform(
  schema: FieldSchema,
): (value: string, ctx: { addIssue(issue: { code: "custom"; message: string; params: { violation?: FieldViolation }; input: string }): void }) => string;

/** Experimental: `v.pipe(v.string(), v.rawTransform(valibotTransform(schema)))` in Valibot 1: the accepted text, or each violation as an issue. */
export declare function valibotTransform<Never>(
  schema: FieldSchema,
): (context: { dataset: { value: string }; addIssue(info: { message: string }): void; NEVER: Never }) => string | Never;

/** Experimental: check an input or textarea on every edit and set its custom validity from the first violation; returns a function that stops. */
export declare function bindInputValidity(
  element: { value: string; setCustomValidity(message: string): void; addEventListener(type: "input", listener: () => void): void; removeEventListener(type: "input", listener: () => void): void },
  schema: FieldSchema,
): () => void;

/** Options of `loadTextPolicy`. */
export interface LoadOptions {
  /** With no `source`: false loads the baseline module even where the engine supports WebAssembly SIMD. The default picks the SIMD build when the engine supports it. */
  simd?: boolean;
}

/** Load the WebAssembly module and return the API. With no `source`, loads the SIMD build beside the module if the engine supports SIMD, and the baseline build otherwise. */
export declare function loadTextPolicy(
  source?: Uint8Array | ArrayBuffer | Response | WebAssembly.Module | string | URL,
  options?: LoadOptions,
): Promise<TextPolicy>;
