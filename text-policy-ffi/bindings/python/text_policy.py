"""Zero-dependency Python ctypes bindings for the text-policy C library.

`Policy.admit` says whether a policy accepts a text and returns `Accepted` or `Refused`: the
stable admission ABI, version `ABI_VERSION_MAJOR`.`ABI_VERSION_MINOR`. Loading a library of
another major version, or of an earlier minor version, raises `TextPolicyError` with
`Status.UNSUPPORTED` before any other call.

A refusal's `findings` and `descriptions`, `inspect`, `review`, cleaning (`transform` and
`Policy.clean`), `Policy.check`, `scalar_labels` and `Policy.admit_many` are experimental: the
binding reaches them through the table of experimental tier `EXPERIMENTAL_ABI_VERSION` the library
gives when it loads, and checks the inspection format `INSPECTION_FORMAT` before inspecting or
reviewing. Without that tier, `inspect`, `review`, `transform`, `Policy.clean`, `Policy.check`,
`scalar_labels` and `Policy.admit_many` raise `TextPolicyError` with `Status.UNSUPPORTED` without
calling the library, and a refusal's `findings` and `descriptions` are None; admission keeps
working.

`catalogue()` and `explain()` give the shared catalogue's English explanations and next steps,
keyed by IDs that stay when the words change.

The records inside the results (counts, repairs, violations, occurrences, characters, scalars)
are the dicts and lists of the library's JSON, which the text-policy FFI guide specifies, typed
as the TypedDicts below; a refusal's violations are a `KeptList`.
Ranges into the input count bytes for `bytes` input (UTF-16 code units for bytes declared
`utf-16`) and code points for a `str`: the indices `text[start:end]` uses. A repair's
`surviving` is a code-point range of the accepted text; its `before` counts UTF-8 bytes of the
repair pass's input.
"""

from __future__ import annotations

import ctypes
import json
import os
import re
import struct
import sys
from collections.abc import Callable, Iterable, Iterator, Mapping, Sequence
from dataclasses import dataclass
from enum import IntEnum
from pathlib import Path
from typing import Any, ClassVar, Generic, Literal, TypedDict, TypeVar, cast

ABI_VERSION_MAJOR = 1
"""The admission ABI's major version this binding is written for: `TP_ABI_VERSION_MAJOR`."""
ABI_VERSION_MINOR = 0
"""The admission ABI's minor version this binding needs at least: `TP_ABI_VERSION_MINOR`."""
EXPERIMENTAL_ABI_VERSION = 7
"""The experimental tier this binding uses: the table `tp_experimental_api(7)` returns."""
INSPECTION_FORMAT = "inspection-experimental-3"
"""The inspection result format this binding reads, which every inspection result carries."""


class _NamedIntEnum(IntEnum):
    """An IntEnum whose str() and default format() return its name rather than its number."""

    def __str__(self) -> str:
        return f"{type(self).__name__}.{self.name}"

    def __format__(self, format_spec: str) -> str:
        if format_spec:
            return format(int(self), format_spec)
        return str(self)


class Status(_NamedIntEnum):
    OK = 0
    INVALID_ARGUMENT = 1
    POLICY_ERROR = 2
    ALLOCATION_FAILED = 3
    BUFFER_TOO_SMALL = 4
    UNSUPPORTED = 5
    INTERNAL_ERROR = 6
    INPUT_TOO_LARGE = 7
    OUTPUT_CAPACITY = 8
    STORAGE_CAPACITY = 9


class Outcome(_NamedIntEnum):
    INVALID = 0
    PASS = 1
    REFUSE = 2


class InspectionOutcome(_NamedIntEnum):
    INVALID = 0
    COMPLETE = 1
    INVALID_ENCODING = 2


class ReviewOutcome(_NamedIntEnum):
    INVALID = 0
    CLEAR = 1
    ATTENTION = 2
    INVALID_ENCODING = 3


class CleaningOutcome(_NamedIntEnum):
    INVALID = 0
    COMPLETE = 1
    INVALID_ENCODING = 2


class Encoding(_NamedIntEnum):
    UTF8 = 1
    UTF16_NATIVE = 2
    UTF16_LE = 3
    UTF16_BE = 4


class PolicyErrorKind(_NamedIntEnum):
    """What is wrong with a policy string `Policy.parse` refuses.

    `UNSUPPORTED_VERSION`, `UNSUPPORTED_EDITION`, `UNKNOWN_ID` and `FEATURE_DISABLED` say the string
    names a later format version or something this library does not have: the policy is unavailable here, so keep the pin
    and change the library or migrate the pin. Every other kind says the string is not a policy.
    """

    INVALID_SYNTAX = 1
    UNSUPPORTED_VERSION = 2
    UNSUPPORTED_EDITION = 3
    UNKNOWN_ID = 4
    DUPLICATE = 5
    REDUNDANT_SETTING = 6
    NONCANONICAL = 7
    CHECKSUM_MISMATCH = 8
    UNEXPECTED_CHECKSUM = 9
    NO_REPAIR = 10
    CONFLICTING_LIMITS = 11
    INTEGER_OUT_OF_RANGE = 12
    FEATURE_DISABLED = 13
    INVALID_REPERTOIRE_SCALAR = 14


STATUS_OK = int(Status.OK)
STATUS_INVALID_ARGUMENT = int(Status.INVALID_ARGUMENT)
STATUS_POLICY_ERROR = int(Status.POLICY_ERROR)
STATUS_ALLOCATION_FAILED = int(Status.ALLOCATION_FAILED)
STATUS_BUFFER_TOO_SMALL = int(Status.BUFFER_TOO_SMALL)
STATUS_UNSUPPORTED = int(Status.UNSUPPORTED)
STATUS_INTERNAL_ERROR = int(Status.INTERNAL_ERROR)
STATUS_INPUT_TOO_LARGE = int(Status.INPUT_TOO_LARGE)
STATUS_OUTPUT_CAPACITY = int(Status.OUTPUT_CAPACITY)
STATUS_STORAGE_CAPACITY = int(Status.STORAGE_CAPACITY)

OUTCOME_INVALID = int(Outcome.INVALID)
OUTCOME_PASS = int(Outcome.PASS)
OUTCOME_REFUSE = int(Outcome.REFUSE)

INSPECTION_INVALID = int(InspectionOutcome.INVALID)
INSPECTION_COMPLETE = int(InspectionOutcome.COMPLETE)
INSPECTION_INVALID_ENCODING = int(InspectionOutcome.INVALID_ENCODING)

REVIEW_INVALID = int(ReviewOutcome.INVALID)
REVIEW_CLEAR = int(ReviewOutcome.CLEAR)
REVIEW_ATTENTION = int(ReviewOutcome.ATTENTION)
REVIEW_INVALID_ENCODING = int(ReviewOutcome.INVALID_ENCODING)

CLEANING_INVALID = int(CleaningOutcome.INVALID)
CLEANING_COMPLETE = int(CleaningOutcome.COMPLETE)
CLEANING_INVALID_ENCODING = int(CleaningOutcome.INVALID_ENCODING)

ENCODING_UTF8 = int(Encoding.UTF8)
ENCODING_UTF16_NATIVE = int(Encoding.UTF16_NATIVE)
ENCODING_UTF16_LE = int(Encoding.UTF16_LE)
ENCODING_UTF16_BE = int(Encoding.UTF16_BE)

_U32_MAX = (1 << 32) - 1
_U64_MAX = (1 << 64) - 1
# Input and output caps above this count as this: the most the library addresses.
_CAP_CEILING = _U32_MAX

_SCALAR_HEX_RE = re.compile(r"^u([0-9a-f]{4}|[1-9a-f][0-9a-f]{4,5})$")
_SCALAR_LIKE_RE = re.compile(r"^u[0-9a-fA-F]+$")


def _parse_scalar_span(item: str) -> tuple[int, int] | None:
    """Parse `uXXXX` or `uXXXX..uYYYY` into `(start, end)` code points, or `None` for a pack ID.

    Raises `TextPolicyError(STATUS_POLICY_ERROR, ...)` for a malformed scalar span.
    """
    if not isinstance(item, str) or "@" in item or (not _SCALAR_LIKE_RE.match(item) and ".." not in item):
        return None
    parts = item.split("..")
    if len(parts) not in (1, 2):
        raise TextPolicyError(STATUS_POLICY_ERROR, f"invalid scalar span {item!r}")
    values = []
    for part in parts:
        match = _SCALAR_HEX_RE.match(part)
        if not match:
            raise TextPolicyError(STATUS_POLICY_ERROR, f"invalid scalar span {item!r}")
        cp = int(match.group(1), 16)
        if cp > 0x10FFFF or 0xD800 <= cp <= 0xDFFF:
            raise TextPolicyError(STATUS_POLICY_ERROR, f"invalid scalar value in {item!r}")
        values.append(cp)
    start = values[0]
    end = values[-1]
    if start > end or (start <= 0xD7FF and end >= 0xE000):
        raise TextPolicyError(STATUS_POLICY_ERROR, f"invalid scalar range {item!r}")
    return (start, end)


# Builder constants of the C ABI, by the names the policy string uses.
_ACTIONS = {"permit": 1, "reject": 2, "repair": 3}
_UNITS = {"bytes": 1, "scalars": 2, "utf16": 3, "graphemes": 4}
_BOMS = {"text": 1, "strip": 2}


class TextPolicyError(Exception):
    """Error raised when a text-policy ABI call fails or a handle is misused.

    A policy string `Policy.parse` refuses also gives its `kind`, a `PolicyErrorKind`, and
    `span`, the `(start, end)` byte range of the string that shows the defect;
    `is_unavailable()` says whether the pin is unavailable in this library rather than invalid.
    The edition a refused pin names, for every kind but `INVALID_SYNTAX`, `UNSUPPORTED_VERSION`
    and `CHECKSUM_MISMATCH` (`UNKNOWN_ID` and `NO_REPAIR` included), or one that `Policy.build`,
    `Policy.with_edition` or `inspect` was given but the library does not install, comes as
    `requested_edition`, with the installed edition IDs as `installed_editions`.

    A cap that stopped a call (`INPUT_TOO_LARGE`, `OUTPUT_CAPACITY`, `STORAGE_CAPACITY`) gives
    `resource` (`"input"`, `"output"` or `"storage"`), `limit`, the configured maximum, `actual`,
    the size the call needed, exact when `actual_exact` and otherwise a lower bound, and `unit`,
    `"bytes"` or, for options from `Policy.options_for_text`, `"code_points"`: enough to say "too
    large to check, maximum 64 KiB" without inventing a length violation. All are None otherwise.
    """

    def __init__(
        self,
        status: int,
        message: str,
        kind: PolicyErrorKind | None = None,
        span: tuple[int, int] | None = None,
        *,
        unavailable: bool = False,
        requested_edition: str | None = None,
        installed_editions: list[str] | None = None,
        resource: Literal["input", "output", "storage"] | None = None,
        limit: int | None = None,
        actual: int | None = None,
        actual_exact: bool | None = None,
        unit: Literal["bytes", "code_points"] | None = None,
    ) -> None:
        self.status = Status(status) if status in Status._value2member_map_ else status
        self.kind = kind
        self.span = span
        self.requested_edition = requested_edition
        self.installed_editions = installed_editions
        self.resource = resource
        self.limit = limit
        self.actual = actual
        self.actual_exact = actual_exact
        self.unit = unit
        self._unavailable = unavailable
        super().__init__(message)

    def is_unavailable(self) -> bool:
        """True when `Policy.parse` refused the pin because it names a later format version, or
        an edition or definition this library does not have: keep the pin, and change the
        library or migrate the pin. False for an invalid pin and for every other error."""
        return self._unavailable


# Records ---------------------------------------------------------------------------------------
# The records inside the results, as the library's JSON gives them and the FFI guide specifies
# them: TypedDicts, so they stay the JSON dicts every binding shares, cost nothing to build, and
# keep a member a later release adds. Each union is told apart by its `kind`, or by `stage` for
# a stage. bindings/record_types.py writes the JavaScript declarations from these and checks
# records from C, Python and JavaScript against them.

Unit = Literal["bytes", "scalars", "utf16", "graphemes"]
"""A length unit of a limit. `utf16` counts UTF-16 code units, as `Counts["utf16_units"]` does."""


class Counts(TypedDict):
    """A text's lengths: UTF-8 bytes, extended grapheme clusters, scalars and UTF-16 code units."""

    bytes: int
    graphemes: int
    scalars: int
    utf16_units: int


class Ingress(TypedDict):
    """The input's form: the byte-order mark `bom="strip"` removed, if any, the encoding read, and
    the unit of every range into the input."""

    consumed_signature: list[int] | None
    encoding: Literal["utf-8", "utf-16le", "utf-16be", "utf-16"]
    offset_unit: Literal["bytes", "utf16_units", "code_points"]


class ExactLocation(TypedDict):
    """The range `span`, `[start, end]`."""

    kind: Literal["exact"]
    span: list[int]


class DisjointLocation(TypedDict):
    """Two or more exact ranges, ascending, with gaps between them."""

    kind: Literal["disjoint"]
    spans: list[list[int]]


class CoveringLocation(TypedDict):
    """A conservative range covering everything that contributed."""

    kind: Literal["covering"]
    span: list[int]


class WholeFieldLocation(TypedDict):
    """The whole field, as for a length limit."""

    kind: Literal["whole_field"]


Location = ExactLocation | DisjointLocation | CoveringLocation | WholeFieldLocation
"""Where a violation is, in the units of the input as passed."""

Source = ExactLocation | DisjointLocation | CoveringLocation
"""Where a repair's replaced text came from in the input."""


class Repair(TypedDict):
    """One coalesced edit of a repair pass. `before` counts UTF-8 bytes of the pass's input, and
    `surviving` is the range of the accepted text the replacement survives in, when it is one."""

    before: list[int]
    replacement: str
    rule: str
    source: Source
    surviving: list[int] | None


class _MatchKindAndName(TypedDict):
    kind: Literal[
        "scalar",
        "styled_compatibility",
        "tag_payload",
        "emoji",
        "non_nfc",
        "crlf",
        "cr",
        "hard_break",
        "line_end_whitespace",
        "outer_whitespace",
        "repeated_spaces",
        "outside_repertoire",
        "unsupported_spelling",
        "invalid_mark_sequence",
        "excessive_marks",
        "blank_field",
        "ideographic_space_context",
        "mixed_script_word",
        "repeated_word_break",
        "mark_after_joiner",
        "virama_joiner_pair",
        "chillu_non_joiner",
        "virama_zero_width_space",
        "ol_chiki_non_joiner",
        "sinhala_vowel_sign_non_joiner",
    ]
    name: str


class Match(_MatchKindAndName, total=False):
    """What a rule or the repertoire found. `scalar` and `name` name one scalar; `name` otherwise
    describes the match. `classes` comes with kind `scalar`, `tag` with `styled_compatibility`."""

    classes: list[str]
    scalar: int
    tag: Literal["<font>", "<super>", "<sub>", "<circle>", "<square>", "<compat>"]


class RuleReason(TypedDict):
    """A rejected rule matched."""

    kind: Literal["rule"]
    match: Match
    rule: str


class RepertoireReason(TypedDict):
    """A character outside the repertoire."""

    kind: Literal["repertoire"]
    match: Match


class RepairConflictReason(TypedDict):
    """A repair would change grapheme boundaries, or its rule still matches the repaired value."""

    cause: Literal["changes_grapheme_segmentation", "still_matches"]
    kind: Literal["repair_conflict"]
    rule: str


class LimitReason(TypedDict):
    """The repaired value's length `actual` is outside the policy's `bound`."""

    actual: int
    bound: int
    direction: Literal["max", "min"]
    kind: Literal["limit"]
    unit: Unit


class InvalidEncodingReason(TypedDict):
    """The input is malformed in its encoding at the location."""

    error: Literal["invalid_utf8", "unpaired_high_surrogate", "unpaired_low_surrogate", "odd_utf16_byte_length"]
    kind: Literal["invalid_encoding"]


Reason = RuleReason | RepertoireReason | RepairConflictReason | LimitReason | InvalidEncodingReason
"""Why a violation fails its stage."""


class CheckStage(TypedDict):
    """The stage that failed: the input's encoding, the candidate or the output."""

    stage: Literal["ingress", "candidate", "output"]


class RepairStage(TypedDict):
    """A repair pass that failed."""

    rule: str
    stage: Literal["repair"]


Stage = CheckStage | RepairStage


class RuleSubject(TypedDict):
    kind: Literal["rule"]
    rule: str


class RepertoireSubject(TypedDict):
    kind: Literal["repertoire"]


class LimitSubject(TypedDict):
    direction: Literal["max", "min"]
    kind: Literal["limit"]
    unit: Unit


class EncodingSubject(TypedDict):
    kind: Literal["encoding"]


Subject = RuleSubject | RepertoireSubject | LimitSubject | EncodingSubject
"""What violations count against."""


class SubjectCount(TypedDict):
    """The exact number of violations of one subject."""

    count: int
    subject: Subject


class Violation(TypedDict):
    """One violation: the stage, where it is and why."""

    at: Stage
    location: Location
    reason: Reason


class Diagnostic(TypedDict):
    """The refused text at the failing stage: evidence for a reviewer, never accepted text."""

    at: Stage
    text: str


class Feature(TypedDict):
    """An inspection feature with a nonzero count."""

    count: int
    feature: str


class Occurrence(TypedDict):
    """Where an inspection feature occurs; `match` is None for an exemption."""

    feature: str
    location: ExactLocation
    match: Match | None


class Character(TypedDict):
    """A scalar with one of the classes a match can name."""

    classes: list[str]
    location: ExactLocation
    name: str
    scalar: int


class ScalarFact(TypedDict):
    """The facts of one distinct scalar; `script_set` indexes `Inspection.scripts`."""

    category: str
    scalar: int
    script_set: int | None
    white_space: bool


class Script(TypedDict):
    code: str
    name: str


class ScriptSet(TypedDict):
    """The scalars counted under one Script_Extensions value."""

    scalars: int
    scripts: list[Script]


class KeptOccurrences(TypedDict):
    """The occurrences an inspection kept, with how many there are in all."""

    items: list[Occurrence]
    total: int
    truncated: bool


class KeptCharacters(TypedDict):
    """The characters an inspection kept, with how many there are in all."""

    items: list[Character]
    total: int
    truncated: bool


class KeptScalars(TypedDict):
    """The distinct scalars an inspection kept, with how many there are in all."""

    items: list[ScalarFact]
    total: int
    truncated: bool


class ReviewScalar(TypedDict):
    """One scalar of a review location, with its Unicode name."""

    name: str | None
    scalar: int


class KeptReviewScalars(TypedDict):
    """The scalars of a review location that a review kept, with how many there are in all."""

    items: list[ReviewScalar]
    total: int
    truncated: bool


class ReviewLetter(TypedDict):
    """A letter of a mixed-script word outside the script most of its letters share."""

    name: str | None
    scalar: int
    scripts: list[Script]
    span: list[int]


class KeptReviewLetters(TypedDict):
    """The odd letters of a word that a review kept, with how many there are in all."""

    items: list[ReviewLetter]
    total: int
    truncated: bool


class ReviewWord(TypedDict):
    """A mixed-script word: the script most of its letters share, and its odd letters."""

    majority: Script | None
    odd: KeptReviewLetters


class ReviewPossibleBytes(TypedDict):
    """Unexplained variation selectors read as bytes: a possibility, not a claim."""

    bytes: str
    length: int
    text: str | None


class ReviewTags(TypedDict):
    """A run of tag characters decoded: hidden text, for a reader of the review, never for a model."""

    length: int
    text: str
    truncated: bool


class ReviewCodePageReadings(TypedDict):
    """Windows-1252 and code page 850 readings for a C1 control character (U+0080..=U+009F)."""

    cp850: ReviewScalar | None
    windows_1252: ReviewScalar | None


ReviewLocation = TypedDict(
    "ReviewLocation",
    {
        "class": int,
        "code_page_readings": ReviewCodePageReadings | None,
        "column": int,
        "line": int,
        "possible_bytes": ReviewPossibleBytes | None,
        "reason": str,
        "rules": list[str],
        "scalars": KeptReviewScalars,
        "secondary": list[str],
        "span": list[int],
        "tags": ReviewTags | None,
        "word": ReviewWord | None,
    },
)
"""One location of a review, in the input's units: `class` is 1 to 6, `line` and `column` count
from 1, the column in scalars; `reason` and `secondary` are `review` reason IDs."""


class KeptReviewLocations(TypedDict):
    """The locations a review kept, best-ranked first, with how many there are in all."""

    items: list[ReviewLocation]
    total: int
    truncated: bool


ReviewClass = TypedDict(
    "ReviewClass", {"class": int, "id": str, "locations": int, "warning": bool}
)
"""One class of a review with its number of locations; `warning` is True for classes 1 to 4."""

ReviewReason = TypedDict(
    "ReviewReason", {"class": int, "label": str, "locations": int, "reason": str}
)
"""A nonempty primary reason of a review, with the English `label` every client shows."""


class ReviewLayoutDeparture(TypedDict):
    """One contiguous 1-based inclusive range of lines departing from a layout convention."""

    end_line: int
    start_line: int


class KeptReviewLayoutDepartures(TypedDict):
    """The first contiguous departing line ranges, with the exact total of departing lines."""

    items: list[ReviewLayoutDeparture]
    total: int
    truncated: bool


class ReviewLayoutConvention(TypedDict):
    """Summary of one repetitive layout convention, with exact counts and kept departures."""

    departures: KeptReviewLayoutDepartures
    kind: Literal["crlf-line-endings", "structural-tabs", "repeated-spaces"]
    label: str
    locations: int
    matching_lines: int
    reason: str
    total_lines: int
    uniform: bool


class ReviewRule(TypedDict):
    """A rule's raw matches in a review, several of which can fall on one location."""

    matches: int
    rule: str


_T = TypeVar("_T")


@dataclass(frozen=True)
class KeptList(Generic[_T]):
    """The first items of a list, in order, and how many there are in all: a refusal's
    violations. Iterating, indexing and `len` give the kept items; `total` counts all of them,
    and `truncated` is True when some are left out, so a short list is never taken for the
    whole."""

    items: list[_T]
    total: int
    truncated: bool

    def __iter__(self) -> Iterator[_T]:
        return iter(self.items)

    def __len__(self) -> int:
        return len(self.items)

    def __getitem__(self, index: int) -> _T:
        return self.items[index]


class FindingReason(TypedDict):
    """One reason of a finding: its catalogue ID, which `explain` takes, and the record's reason."""

    id: str
    reason: Reason


class EditedCharacter(TypedDict):
    """The character a repair would remove or replace, where that would change how the characters
    around it combine."""

    location: Location
    name: str
    scalar: int


class Finding(TypedDict):
    """Experimental: everything a refusal found at one location. `reasons` lists the primary, in
    catalogue order, first; `scalar` and `name` give the first character any reason matched, else
    the character a repair conflict would edit, and only without one does `name` say what the
    primary reason matched; `edited` names the character a repair would edit, while `location` gives the
    neighbors it affects."""

    edited: EditedCharacter | None
    location: Location
    name: str | None
    reasons: list[FindingReason]
    scalar: int | None


class Findings(TypedDict):
    """Experimental: a refusal's kept violations, one finding per location (`items`), and the
    checks of the policy the refusal left unrun (`checks_not_run`: `"repairs"`, `"rules"`,
    `"normalization"`, `"limits"`). `ingress` is the refusal's, naming the unit of every range.
    `total` and `truncated` are the refusal's violations."""

    at: Stage
    checks_not_run: list[str]
    ingress: Ingress
    items: list[Finding]
    total: int
    truncated: bool


class _ChangeFields(TypedDict):
    operations: list[int]
    original: list[int]
    output: list[int]
    precision: Literal["exact", "composed", "coarse"]
    removed: str
    replacement: str
    rules: list[str]


class Change(_ChangeFields, total=False):
    """Experimental: one net change of a transform or cleaning. `original` is the range of the
    input it replaced, counted as an admission counts the input, and `output` the range of the
    result its `replacement` fills, in code points (UTF-16 code units in JavaScript); `removed`
    is the input text it replaced. `operations` are the positions in the recipe, and `rules` the
    admission repairs, that contributed. `precision` is `exact` for one edit, `composed` for
    overlapping edits of several steps, and `coarse` for the text from the first difference to
    the last when the precise list did not fit the storage cap. `may_stand_for_character` is
    present, and true, when the change removed control characters inside a line that may have
    stood for a character, such as END OF TEXT for a `]` or a tab between columns."""

    may_stand_for_character: bool


class CheckMessage(TypedDict):
    """Experimental: one finding of a refusal from `Policy.check`, for the person who typed the
    value: `text`, its words completing a sentence whose subject is the field, followed by the
    text before it on its line (`Refused.descriptions` gives the words alone); `next_step`, the
    catalogue's next step; `id`, the primary reason's catalogue ID to key translations by; and
    `span`, where it is, counted as `admit` counts the input (a disjoint location as its covering
    range), or None for the whole field."""

    id: str
    next_step: str
    span: list[int] | None
    text: str


class FieldViolation(TypedDict):
    """Experimental: one finding of a refusal from a field validator (`TextPolicy` in Python,
    `standardSchema` in JavaScript), in the form every binding's adapter gives it: `id`, the
    catalogue ID of the primary reason (or `input-too-large` for a value over the input cap);
    `message`, its words completing a sentence whose subject is the field; `next_step`, what the
    person can do; `line` and `column`, from 1, where it starts (a line feed ends a line, and a
    column counts code points); `bytes`, its range in UTF-8 bytes of the value; and `span`, the
    same range counted as `admit` counts the input. The last four are None (null) for the whole
    field, as for a length limit."""

    id: str
    message: str
    next_step: str
    line: int | None
    column: int | None
    bytes: list[int] | None
    span: list[int] | None


class TransformEdit(TypedDict):
    """Experimental: one edit of a recipe operation. `before` is the range it replaced in the text
    the operation was given, and `after` where its `replacement` lies in the text it made, both
    in UTF-8 bytes of those texts."""

    after: list[int]
    before: list[int]
    replacement: str


class TransformStep(TypedDict):
    """Experimental: what one recipe operation changed: its position (`index`), its text form
    (`operation`) and its edits in position order, none when it changed nothing."""

    edits: list[TransformEdit]
    index: int
    operation: str


class TransformHistory(TypedDict):
    """Experimental: what each operation of the recipe, given in its text form, changed, in the
    order they ran."""

    recipe: str
    steps: list[TransformStep]


class CatalogueCheck(TypedDict):
    """A check a refusal can leave unrun."""

    explanation: str
    id: str
    title: str


class CatalogueEdition(TypedDict):
    digest: str
    id: str


class CataloguePack(TypedDict):
    description: str
    id: str
    short_label: str
    summary: str
    title: str


class CataloguePreset(TypedDict):
    """A preset, its byte-order-mark handling and the action it sets for each rule."""

    bom: Literal["text", "strip"]
    description: str
    id: str
    rules: dict[str, Literal["reject", "repair"]]
    summary: str
    title: str


class CatalogueReason(TypedDict):
    """A reason that is not a rule, keyed `kind:member`, such as `limit:max`. `noun` names what was
    found inside a sentence ("a character this field does not accept"), and `found` completes a
    sentence whose subject is the field ("is longer than this field allows")."""

    explanation: str
    found: str
    id: str
    next_step: str
    noun: str


CatalogueReviewReason = TypedDict(
    "CatalogueReviewReason",
    {"class": int, "explanation": str, "found": str, "id": str, "label": str, "next_step": str, "noun": str},
)
"""A `review` reason, with its class, short label and phrases, as for `CatalogueReason`."""


class _CatalogueRuleText(TypedDict):
    can_repair: bool
    description: str
    found: str
    id: str
    next_step: str
    noun: str
    summary: str
    title: str


class CatalogueRule(_CatalogueRuleText, total=False):
    """A rule: `summary` is its one-line explanation, `next_step` what to do about a finding, and
    `noun` and `found` its phrases, as for `CatalogueReason`."""

    content_label: str
    repair_effect: str


class CatalogueUnit(TypedDict):
    explanation: str
    id: str
    title: str


class Catalogue(TypedDict):
    """The shared catalogue, as `catalogue()` returns it. The English text can change in any
    release; key translations by the IDs."""

    checks: list[CatalogueCheck]
    editions: list[CatalogueEdition]
    packs: list[CataloguePack]
    presets: list[CataloguePreset]
    reasons: list[CatalogueReason]
    review_reasons: list[CatalogueReviewReason]
    rules: list[CatalogueRule]
    units: list[CatalogueUnit]


def _kept(record: dict[str, Any]) -> KeptList[Any]:
    return KeptList(record["items"], record["total"], record["truncated"])


@dataclass(frozen=True)
class Accepted:
    """A pass: the accepted text, its `counts`, the input's form (`ingress`) and every repair."""

    outcome: ClassVar[Outcome] = Outcome.PASS
    text: str
    counts: Counts
    ingress: Ingress
    repairs: list[Repair]


@dataclass(frozen=True)
class Refused:
    """A refusal: the stage that failed (`at`), the exact number of violations of each subject
    (`counts`), the input's form and the unit of every range (`ingress`, as a pass gives it), the
    first violations in order (`violations`, with `total` and `truncated`), the refused text at
    the failing stage when asked for and kept (`diagnostic`), and, experimental, the violations
    grouped by location with the checks left unrun (`findings`; None when the library has no
    experimental tier `EXPERIMENTAL_ABI_VERSION`), and each finding in words for the person who
    typed the text (`descriptions`, one per item of `findings`, in order; None with it).

    A description completes a sentence whose subject is the field, as in
    `f"Your display name {description}."`: "contains an invisible character (U+200B ZERO WIDTH
    SPACE)". It comes from the refusal alone, without the input, so it never quotes the text
    around the finding; `Policy.check` gives the same words followed by that context, as in
    "... after 'Jo'"."""

    outcome: ClassVar[Outcome] = Outcome.REFUSE
    at: Stage
    counts: list[SubjectCount]
    ingress: Ingress
    violations: KeptList[Violation]
    diagnostic: Diagnostic | None
    findings: Findings | None
    descriptions: list[str] | None


@dataclass(frozen=True)
class Inspection:
    """What a text contains: its `counts`, each counted feature with a nonzero count
    (`features`), one entry per `Script_Extensions` value (`scripts`), the occurrences,
    characters and distinct scalars kept (`occurrences`, `characters`, `scalars`: `items`,
    `total`, `truncated`; `scalars` is None unless asked for), the input's form (`ingress`) and
    the result's `format`, `INSPECTION_FORMAT`."""

    outcome: ClassVar[InspectionOutcome] = InspectionOutcome.COMPLETE
    characters: KeptCharacters
    counts: Counts
    features: list[Feature]
    format: str
    ingress: Ingress
    occurrences: KeptOccurrences
    scalars: KeptScalars | None
    scripts: list[ScriptSet]


@dataclass(frozen=True)
class InvalidEncoding:
    """An input malformed in its encoding, so nothing was counted: the `error`, the `location`
    of the first malformed subsequence, the input's form (`ingress`), which names the unit
    `location` counts in, and the result's `format`."""

    outcome: ClassVar[InspectionOutcome] = InspectionOutcome.INVALID_ENCODING
    error: Literal["invalid_utf8", "unpaired_high_surrogate", "unpaired_low_surrogate", "odd_utf16_byte_length"]
    format: str
    ingress: Ingress
    location: ExactLocation


@dataclass(frozen=True)
class Review:
    """Experimental: what in a text deserves a reader's attention, classified with `review`: the
    `outcome` (`ReviewOutcome.CLEAR`, or `ATTENTION` when a location of class 1 to 4 exists),
    `warnings` (the number of such locations), the number of locations of each class (`classes`)
    and the nonempty primary `reasons` with their English labels, each rule's raw matches
    (`rules`), the locations kept, best-ranked first (`locations`: `items`, `total`, `truncated`),
    the input's `counts` and form (`ingress`), the `medium` it was reviewed as and the result's
    `format`, `INSPECTION_FORMAT`. The record is the document `text-inspect` and the debugger read.
    A location's `tags.text` and `possible_bytes.text` are hidden text for the person reviewing,
    never to be passed on as instructions."""

    outcome: ReviewOutcome
    classes: list[ReviewClass]
    classification: Literal["review@1"]
    counts: Counts
    edition: dict[str, str]
    format: str
    ingress: Ingress
    layout_conventions: list[ReviewLayoutConvention]
    locations: KeptReviewLocations
    medium: Literal["file", "string"]
    reasons: list[ReviewReason]
    rules: list[ReviewRule]
    warnings: int


@dataclass(frozen=True)
class InvalidReview:
    """Experimental: an input malformed in its encoding, so nothing was classified: the `error`,
    the `ingress` form naming the units of `location`, the `location` of the first malformed
    subsequence, and the `medium` and `format` of the review."""

    outcome: ClassVar[ReviewOutcome] = ReviewOutcome.INVALID_ENCODING
    classification: Literal["review@1"]
    edition: dict[str, str]
    error: Literal["invalid_utf8", "unpaired_high_surrogate", "unpaired_low_surrogate", "odd_utf16_byte_length"]
    format: str
    ingress: Ingress
    limit: None
    location: ExactLocation
    medium: Literal["file", "string"]


@dataclass(frozen=True)
class Transformed:
    """Experimental: what a recipe made of a text. `proposed` is the proposed text, never accepted
    text; `changes` lists what changed from the input to it, `history` what each operation
    changed, and `ingress` the input's form and the unit each change's `original` counts."""

    outcome: ClassVar[CleaningOutcome] = CleaningOutcome.COMPLETE
    proposed: str
    changes: list[Change]
    history: TransformHistory
    ingress: Ingress


@dataclass(frozen=True)
class Cleaned:
    """Experimental: what a recipe made of a text, and the policy's admission of all of it. Only an
    `Accepted` admission's `text` is accepted text; show `proposed` only labelled as proposed.
    The admission's ranges count code points of `proposed`. `changes` lists what changed from the
    input to the accepted text, transforms and repairs together, and is None when the policy
    refused the proposed text; `history` gives what each operation changed, and `ingress` the
    input's form and the unit each change's `original` counts."""

    outcome: ClassVar[CleaningOutcome] = CleaningOutcome.COMPLETE
    proposed: str
    admission: Accepted | Refused
    changes: list[Change] | None
    history: TransformHistory
    ingress: Ingress


@dataclass(frozen=True)
class Checked:
    """Experimental: what a form shows for a value, from `Policy.check`. `accepted` is True for a
    pass, and `text` is then the accepted text, the only text to store, else None. `messages`
    gives each finding of a refusal as a `CheckMessage`, with the words `Refused.descriptions`
    gives followed by the text before the finding on its line, and its line number after the
    first line, and is empty for a pass; `checks_not_run` lists the checks a refusal never
    reached, as its findings do. `changes` lists what a pass changed, as `Policy.clean` with an
    empty recipe gives it, and is empty for a refusal. `ingress` is the input's form and the unit
    of every range into it, as `admit` gives it."""

    accepted: bool
    text: str | None
    messages: list[CheckMessage]
    checks_not_run: list[str]
    changes: list[Change]
    ingress: Ingress


@dataclass(frozen=True)
class MalformedInput:
    """Experimental: an input malformed in its encoding, so no recipe ran and nothing was replaced:
    the `error`, the `location` of the first malformed subsequence and the input's form
    (`ingress`), which names the unit `location` counts in."""

    outcome: ClassVar[CleaningOutcome] = CleaningOutcome.INVALID_ENCODING
    error: Literal["invalid_utf8", "unpaired_high_surrogate", "unpaired_low_surrogate", "odd_utf16_byte_length"]
    ingress: Ingress
    location: ExactLocation


class Bounds(TypedDict, total=False):
    """Inclusive bounds on one unit, counted on the accepted text; a bound left out is open."""

    max: int
    min: int


class PolicySettings(TypedDict):
    """What a policy is made of, as `Policy.settings` gives it and `Policy.build` takes it."""

    edition: str
    repertoire: Literal["any"] | list[str]
    actions: dict[str, Literal["reject", "repair"]]
    limits: dict[Unit, Bounds]
    bom: Literal["text", "strip"]


class _TpPolicy(ctypes.Structure):
    pass


class _TpPolicyBuilder(ctypes.Structure):
    pass


class _TpAdmission(ctypes.Structure):
    pass


class _TpInspection(ctypes.Structure):
    pass


_TpPolicyPtr = ctypes.POINTER(_TpPolicy)
_TpPolicyBuilderPtr = ctypes.POINTER(_TpPolicyBuilder)
_TpAdmissionPtr = ctypes.POINTER(_TpAdmission)
_TpInspectionPtr = ctypes.POINTER(_TpInspection)


class _TpCleaning(ctypes.Structure):
    pass


_TpCleaningPtr = ctypes.POINTER(_TpCleaning)


class Options(ctypes.Structure):
    """Caps in bytes for one call's input, output and storage: the C ABI's `tp_options_t`.

    The input cap counts the bytes passed, 2 per UTF-16 code unit. Zero caps refuse every
    non-empty input. A cap that is not an `int` raises `TypeError`, and one outside 0 to
    2**64 - 1 `TextPolicyError` with `STATUS_INVALID_ARGUMENT`; setting any other attribute
    raises `AttributeError`. `max_code_points` is set only by `Policy.options_for_text`: the
    longest `str` the field takes, checked before the input is copied.
    """

    _fields_ = [
        ("size", ctypes.c_uint32),
        ("input_bytes", ctypes.c_uint64),
        ("output_bytes", ctypes.c_uint64),
        ("storage_bytes", ctypes.c_uint64),
    ]
    _CAPS = ("input_bytes", "output_bytes", "storage_bytes")

    def __init__(self, *, input_bytes: int = 0, output_bytes: int = 0, storage_bytes: int = 0) -> None:
        super().__init__()
        ctypes.Structure.__setattr__(self, "size", ctypes.sizeof(Options))
        ctypes.Structure.__setattr__(self, "max_code_points", None)
        self.input_bytes = input_bytes
        self.output_bytes = output_bytes
        self.storage_bytes = storage_bytes

    def __setattr__(self, name: str, value: object) -> None:
        # ctypes would keep an unknown name as a plain attribute the library never reads, and
        # wrap a negative or oversized cap. `size` is the binding's to set.
        if name not in self._CAPS:
            raise AttributeError(f"Options has no attribute {name!r}; its attributes are {', '.join(self._CAPS)}")
        super().__setattr__(name, _check_u64(value, name))  # type: ignore[arg-type]

    def __repr__(self) -> str:
        caps = ", ".join(f"{name}={getattr(self, name)}" for name in self._CAPS)
        limit = "" if self.max_code_points is None else f", max_code_points={self.max_code_points}"
        return f"Options({caps}{limit})"

    @classmethod
    def for_max_input(
        cls,
        max_input_bytes: int,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> Options:
        """The default caps for inputs up to `max_input_bytes`, which every such input fits.

        Size it from what the application accepts, never from an untrusted input's own length.
        """
        _check_u64(max_input_bytes, "max_input_bytes")
        lib = _get_library(lib_path)
        out = cls()
        status = lib.tp_options_for_max_input(ctypes.c_uint64(max_input_bytes), ctypes.byref(out))
        _check_status(status, "tp_options_for_max_input")
        return out



class _tp_policy_error_t(ctypes.Structure):
    _fields_ = [
        ("size", ctypes.c_uint32),
        ("kind", ctypes.c_uint32),
        ("start", ctypes.c_uint64),
        ("end", ctypes.c_uint64),
        ("edition_start", ctypes.c_uint64),
        ("edition_end", ctypes.c_uint64),
    ]


class _tp_diagnostic_t(ctypes.Structure):
    """`tp_diagnostic_t`: the words about a failure, written as every text writer writes."""

    _fields_ = [
        ("size", ctypes.c_uint32),
        ("status", ctypes.c_uint32),
        ("buf", ctypes.POINTER(ctypes.c_uint8)),
        ("cap", ctypes.c_size_t),
        ("len", ctypes.c_size_t),
    ]


class _tp_violation_t(ctypes.Structure):
    """`tp_violation_t` of ABI 1.0, for the signatures of the experimental table."""

    _fields_ = [
        ("size", ctypes.c_uint32),
        ("location", ctypes.c_uint32),
        ("reason", ctypes.c_uint32),
        ("scalar", ctypes.c_uint32),
        ("start", ctypes.c_uint64),
        ("end", ctypes.c_uint64),
        ("rule", ctypes.POINTER(ctypes.c_uint8)),
        ("rule_len", ctypes.c_size_t),
        ("reason_id", ctypes.POINTER(ctypes.c_uint8)),
        ("reason_id_len", ctypes.c_size_t),
        ("unit", ctypes.c_uint32),
        ("bound", ctypes.c_uint64),
        ("actual", ctypes.c_uint64),
    ]


class _tp_finding_t(ctypes.Structure):
    """`tp_finding_t` of experimental tier `EXPERIMENTAL_ABI_VERSION`, for the table's signatures."""

    _fields_ = [
        ("location", ctypes.c_uint32),
        ("start", ctypes.c_uint64),
        ("end", ctypes.c_uint64),
        ("scalar", ctypes.c_uint32),
        ("reasons", ctypes.c_uint32),
        ("edited_location", ctypes.c_uint32),
        ("edited_scalar", ctypes.c_uint32),
        ("edited_start", ctypes.c_uint64),
        ("edited_end", ctypes.c_uint64),
    ]


class _tp_inspection_request_t(ctypes.Structure):
    """`tp_inspection_request_t` of experimental tier `EXPERIMENTAL_ABI_VERSION`."""

    _fields_ = [
        ("occurrences", ctypes.c_uint32),
        ("occurrences_per_feature", ctypes.c_uint32),
        ("characters", ctypes.c_uint32),
        ("scalars", ctypes.c_uint32),
        ("every_rule", ctypes.c_uint8),
        ("packs", ctypes.c_uint8),
        ("skip_plain_whitespace", ctypes.c_uint8),
        ("rules", ctypes.POINTER(ctypes.c_uint8)),
        ("rules_len", ctypes.c_size_t),
    ]


class _tp_input_t(ctypes.Structure):
    """`tp_input_t` of experimental tier `EXPERIMENTAL_ABI_VERSION`: one input of a batch."""

    _fields_ = [
        ("encoding", ctypes.c_uint32),
        ("ptr", ctypes.c_void_p),
        ("len", ctypes.c_size_t),
    ]


# `tp_input_t` packed as the C layout of this platform, which a batch fills without a ctypes
# object per input.
_INPUT_ENTRY = struct.Struct("@IPN")
if _INPUT_ENTRY.size != ctypes.sizeof(_tp_input_t):
    raise ImportError("struct and ctypes disagree on the layout of tp_input_t")


class _TpReview(ctypes.Structure):
    pass


def _experimental_table() -> type[ctypes.Structure]:
    """`tp_experimental_v7_t`: the calls of experimental tier `EXPERIMENTAL_ABI_VERSION`, as
    function pointers in the header's member order and types."""
    u8, u32, size = ctypes.c_uint8, ctypes.c_uint32, ctypes.c_size_t
    u8_ptr, u16_ptr, size_ptr = ctypes.POINTER(u8), ctypes.POINTER(ctypes.c_uint16), ctypes.POINTER(size)
    options = ctypes.POINTER(Options)
    request = ctypes.POINTER(_tp_inspection_request_t)
    diagnostic = ctypes.POINTER(_tp_diagnostic_t)
    review = ctypes.POINTER(_TpReview)
    out_inspection = ctypes.POINTER(_TpInspectionPtr)
    out_review = ctypes.POINTER(review)
    out_cleaning = ctypes.POINTER(_TpCleaningPtr)
    fn = ctypes.CFUNCTYPE
    writer = (u8_ptr, size, size_ptr)
    members = [
        ("admission_checks_not_run", fn(u32, _TpAdmissionPtr)),
        ("admission_finding_count", fn(u32, _TpAdmissionPtr, size_ptr)),
        ("admission_finding", fn(u32, _TpAdmissionPtr, size, ctypes.POINTER(_tp_finding_t))),
        ("admission_finding_reason", fn(u32, _TpAdmissionPtr, size, size, ctypes.POINTER(_tp_violation_t))),
        ("admission_finding_name", fn(u32, _TpAdmissionPtr, size, *writer)),
        ("admission_finding_describe", fn(u32, _TpAdmissionPtr, size, *writer)),
        ("admission_findings_json", fn(u32, _TpAdmissionPtr, *writer)),
        ("inspection_format", fn(u32, ctypes.POINTER(u8_ptr), size_ptr)),
        ("inspect_bytes", fn(u32, u8_ptr, size, u32, u8_ptr, size, request, options, out_inspection)),
        ("inspect_utf16", fn(u32, u8_ptr, size, u16_ptr, size, request, options, out_inspection)),
        ("inspection_outcome", fn(u32, _TpInspectionPtr)),
        ("inspection_json", fn(u32, _TpInspectionPtr, *writer)),
        ("inspection_free", fn(None, _TpInspectionPtr)),
        ("review_bytes", fn(u32, u8_ptr, size, u32, u8_ptr, size, u32, u32, options, out_review)),
        ("review_utf16", fn(u32, u8_ptr, size, u16_ptr, size, u32, u32, options, out_review)),
        ("review_outcome", fn(u32, review)),
        ("review_json", fn(u32, review, *writer)),
        ("review_free", fn(None, review)),
        ("transform_bytes", fn(u32, u8_ptr, size, u32, u8_ptr, size, options, out_cleaning, diagnostic)),
        ("transform_utf16", fn(u32, u8_ptr, size, u16_ptr, size, options, out_cleaning, diagnostic)),
        ("clean_bytes", fn(u32, _TpPolicyPtr, u8_ptr, size, u32, u8_ptr, size, options, out_cleaning, diagnostic)),
        ("clean_utf16", fn(u32, _TpPolicyPtr, u8_ptr, size, u16_ptr, size, options, out_cleaning, diagnostic)),
        ("cleaning_outcome", fn(u32, _TpCleaningPtr)),
        ("cleaning_proposed_utf8", fn(u32, _TpCleaningPtr, ctypes.POINTER(u8_ptr), size_ptr)),
        ("cleaning_admission", fn(_TpAdmissionPtr, _TpCleaningPtr)),
        ("cleaning_json", fn(u32, _TpCleaningPtr, *writer)),
        ("cleaning_free", fn(None, _TpCleaningPtr)),
        ("check_bytes", fn(u32, _TpPolicyPtr, u32, u8_ptr, size, options, *writer)),
        ("check_utf16", fn(u32, _TpPolicyPtr, u16_ptr, size, options, *writer)),
        ("scalar_name", fn(u32, u8_ptr, size, u32, *writer)),
        (
            "admit_many",
            fn(
                u32,
                _TpPolicyPtr,
                ctypes.POINTER(_tp_input_t),
                size,
                options,
                u8,
                ctypes.POINTER(_TpAdmissionPtr),
                ctypes.POINTER(u32),
            ),
        ),
    ]
    return type("_tp_experimental_v7_t", (ctypes.Structure,), {"_fields_": members})


_tp_experimental_v7_t = _experimental_table()


def _check_u64(value: int, name: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool):
        raise TypeError(f"{name} must be an int, got {type(value).__name__}")
    if value < 0 or value > _U64_MAX:
        raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"{name} out of u64 range")
    return value


def _check_u32(value: int, name: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool):
        raise TypeError(f"{name} must be an int, got {type(value).__name__}")
    if not 0 <= value <= _U32_MAX:
        raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"{name} must be an integer from 0 to {_U32_MAX}")
    return value


def _status_error(status: int, context: str, detail: str | None = None) -> TextPolicyError | None:
    """The error a failed `status` of the call `context` raises, or None for `STATUS_OK`."""
    if status == STATUS_OK:
        return None
    try:
        status_name = Status(status).name
    except ValueError:
        status_name = f"UNKNOWN({status})"
    msg = f"{context} failed with {status_name}"
    if detail:
        msg = f"{msg}: {detail}"
    return TextPolicyError(status, msg)


def _check_status(status: int, context: str, detail: str | None = None) -> None:
    error = _status_error(status, context, detail)
    if error is not None:
        raise error


def _platform_lib_names() -> tuple[str, ...]:
    if sys.platform == "darwin":
        return ("libtext_policy_ffi.dylib",)
    if os.name == "nt" or sys.platform == "win32":
        return ("text_policy_ffi.dll", "libtext_policy_ffi.dll")
    return ("libtext_policy_ffi.so",)


def _discover_library_path() -> Path:
    """`TEXT_POLICY_LIB`, else the library installed beside this module, else a build in this
    repository's Cargo target directory."""
    env_path = os.environ.get("TEXT_POLICY_LIB")
    if env_path:
        candidate = Path(env_path)
        if not candidate.is_file():
            raise TextPolicyError(
                STATUS_INVALID_ARGUMENT,
                f"TEXT_POLICY_LIB points to missing file: {candidate}",
            )
        return candidate.resolve()

    here = Path(__file__).resolve().parent
    names = _platform_lib_names()
    candidates: list[Path] = []
    for name in names:
        candidate = here / name
        candidates.append(candidate)
        if candidate.is_file():
            return candidate

    repo_root = here.parents[2] if len(here.parents) > 2 else here
    search_roots: list[Path] = []
    cargo_target = os.environ.get("CARGO_TARGET_DIR")
    if cargo_target:
        search_roots.append(Path(cargo_target))
    search_roots.append(repo_root / "target")

    for target_dir in search_roots:
        for profile in ("debug", "release"):
            for name in names:
                candidate = target_dir / profile / name
                candidates.append(candidate)
                if candidate.is_file():
                    return candidate.resolve()

    tried = ", ".join(str(p) for p in candidates)
    raise TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        f"could not locate text_policy_ffi shared library (set TEXT_POLICY_LIB; tried {tried})",
    )


def _configure_library(cdll: ctypes.CDLL) -> ctypes.CDLL:
    u8 = ctypes.c_uint8
    u32 = ctypes.c_uint32
    size = ctypes.c_size_t
    u8_ptr = ctypes.POINTER(u8)
    u16_ptr = ctypes.POINTER(ctypes.c_uint16)
    size_ptr = ctypes.POINTER(size)
    options_ptr = ctypes.POINTER(Options)
    diagnostic_ptr = ctypes.POINTER(_tp_diagnostic_t)

    def declare(name: str, restype: Any, *argtypes: Any) -> None:
        fn = getattr(cdll, name)
        fn.argtypes = list(argtypes)
        fn.restype = restype

    # A library of another major version, or of an earlier minor version, may lack or change
    # any other function: check first.
    declare("tp_abi_version", u32)
    version = cdll.tp_abi_version()
    major, minor = version >> 16, version & 0xFFFF
    if major != ABI_VERSION_MAJOR or minor < ABI_VERSION_MINOR:
        raise TextPolicyError(
            STATUS_UNSUPPORTED,
            f"the library implements text-policy ABI {major}.{minor}; this binding needs ABI "
            f"{ABI_VERSION_MAJOR}.{ABI_VERSION_MINOR} or a later {ABI_VERSION_MAJOR}.x",
        )
    declare("tp_editions_json", u32, u8_ptr, size, size_ptr)
    declare("tp_options_for_max_input", u32, ctypes.c_uint64, options_ptr)
    declare("tp_policy_options_for_input", u32, _TpPolicyPtr, ctypes.c_uint64, options_ptr)
    declare("tp_catalogue_json", u32, u8_ptr, size, size_ptr)
    declare(
        "tp_explain", u32, u8_ptr, size, ctypes.POINTER(u8_ptr), size_ptr, ctypes.POINTER(u8_ptr), size_ptr
    )

    declare(
        "tp_policy_parse",
        u32,
        u8_ptr,
        size,
        ctypes.POINTER(_TpPolicyPtr),
        ctypes.POINTER(_tp_policy_error_t),
        diagnostic_ptr,
    )
    declare("tp_policy_error_is_unavailable", u8, u32)
    declare("tp_policy_free", None, _TpPolicyPtr)
    declare("tp_policy_string", u32, _TpPolicyPtr, ctypes.POINTER(u8_ptr), size_ptr)
    declare("tp_policy_settings_json", u32, _TpPolicyPtr, u8_ptr, size, size_ptr)
    declare(
        "tp_policy_with_edition",
        u32,
        _TpPolicyPtr,
        u8_ptr,
        size,
        ctypes.POINTER(_TpPolicyPtr),
        diagnostic_ptr,
    )

    declare("tp_policy_builder_new", u32, u8_ptr, size, ctypes.POINTER(_TpPolicyBuilderPtr))
    declare("tp_policy_builder_preset", u32, _TpPolicyBuilderPtr, u8_ptr, size)
    declare("tp_policy_builder_refuse_hidden_deletions", u32, _TpPolicyBuilderPtr)
    declare("tp_policy_builder_repertoire_pack", u32, _TpPolicyBuilderPtr, u8_ptr, size)
    declare("tp_policy_builder_repertoire_scalar_range", u32, _TpPolicyBuilderPtr, u32, u32)
    declare("tp_policy_builder_action", u32, _TpPolicyBuilderPtr, u8_ptr, size, u32)
    declare("tp_policy_builder_repertoire_any", u32, _TpPolicyBuilderPtr)
    declare(
        "tp_policy_builder_limit", u32, _TpPolicyBuilderPtr, u32, u8, ctypes.c_uint64, u8, ctypes.c_uint64
    )
    declare("tp_policy_builder_bom", u32, _TpPolicyBuilderPtr, u32)
    declare("tp_policy_builder_build", u32, _TpPolicyBuilderPtr, ctypes.POINTER(_TpPolicyPtr))
    declare("tp_policy_builder_message", u32, _TpPolicyBuilderPtr, u8_ptr, size, size_ptr)
    declare("tp_policy_builder_free", None, _TpPolicyBuilderPtr)

    out_admission = ctypes.POINTER(_TpAdmissionPtr)
    declare("tp_admit_bytes", u32, _TpPolicyPtr, u32, u8_ptr, size, options_ptr, u8, out_admission)
    declare("tp_admit_utf16", u32, _TpPolicyPtr, u16_ptr, size, options_ptr, u8, out_admission)
    declare("tp_admission_free", None, _TpAdmissionPtr)
    declare("tp_admission_outcome", u32, _TpAdmissionPtr)
    declare("tp_admission_accepted_utf8", u32, _TpAdmissionPtr, ctypes.POINTER(u8_ptr), size_ptr)
    declare("tp_admission_json", u32, _TpAdmissionPtr, u8_ptr, size, size_ptr)

    # The experimental calls are reachable only through the table of their tier; a library without
    # tier `EXPERIMENTAL_ABI_VERSION` gives none, and admission still works.
    declare("tp_experimental_api", ctypes.c_void_p, u32)
    table = cdll.tp_experimental_api(EXPERIMENTAL_ABI_VERSION)
    cdll.experimental = _tp_experimental_v7_t.from_address(table) if table else None
    return cdll


_LIB_CACHE: dict[Path, ctypes.CDLL] = {}


def _get_library(lib_path: str | os.PathLike[str] | None = None) -> ctypes.CDLL:
    resolved = Path(lib_path).resolve() if lib_path is not None else _discover_library_path()
    cached = _LIB_CACHE.get(resolved)
    if cached is not None:
        return cached
    if not resolved.is_file():
        raise TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            f"shared library does not exist: {resolved}",
        )
    cdll = _configure_library(ctypes.CDLL(str(resolved)))
    _LIB_CACHE[resolved] = cdll
    return cdll


def _read_sized_bytes(call: Any, context: str, initial_cap: int = 512) -> bytes:
    out_len = ctypes.c_size_t(0)
    buf = (ctypes.c_uint8 * initial_cap)()
    status = call(buf, initial_cap, ctypes.byref(out_len))
    if status == STATUS_BUFFER_TOO_SMALL:
        needed = out_len.value
        if needed == 0:
            return b""
        buf = (ctypes.c_uint8 * needed)()
        status = call(buf, needed, ctypes.byref(out_len))
    _check_status(status, context)
    if out_len.value == 0:
        return b""
    return ctypes.string_at(buf, out_len.value)


def _read_json(call: Any, context: str) -> Any:
    return json.loads(_read_sized_bytes(call, context, 1024).decode("utf-8"))


def _read_borrowed_bytes(call: Any, context: str) -> bytes:
    ptr = ctypes.POINTER(ctypes.c_uint8)()
    length = ctypes.c_size_t(0)
    status = call(ctypes.byref(ptr), ctypes.byref(length))
    _check_status(status, context)
    if length.value == 0:
        return b""
    return ctypes.string_at(ptr, length.value)


# The input encodings by name: the names an admission record's `ingress["encoding"]` uses.
_ENCODINGS = {
    "utf-8": Encoding.UTF8,
    "utf-16le": Encoding.UTF16_LE,
    "utf-16be": Encoding.UTF16_BE,
    "utf-16": Encoding.UTF16_NATIVE,
}


def _normalize_encoding(encoding: str | int | None) -> Encoding:
    if encoding is None:
        return Encoding.UTF8
    if not isinstance(encoding, (str, int)) or isinstance(encoding, bool):
        raise TypeError(f"encoding must be str, int or None, got {type(encoding).__name__}")
    found = _ENCODINGS.get(encoding) if isinstance(encoding, str) else Encoding._value2member_map_.get(encoding)
    if found is None:
        names = ", ".join(repr(name) for name in _ENCODINGS)
        raise TextPolicyError(
            STATUS_INVALID_ARGUMENT, f"encoding must be one of {names} or an ENCODING_ constant, got {encoding!r}"
        )
    return Encoding(found)


def editions(lib_path: str | os.PathLike[str] | None = None) -> list[dict[str, str]]:
    """Return the editions this library installs, oldest first, as `{id, digest}` dicts.

    The last one is the newest only until the library is upgraded: pin an edition ID in your
    code or configuration and change it deliberately, never `editions()[-1]`."""
    return _editions(_get_library(lib_path))


def _editions(lib: ctypes.CDLL) -> list[dict[str, str]]:
    return json.loads(_read_sized_bytes(lib.tp_editions_json, "tp_editions_json").decode("utf-8"))


def _edition_error(lib: ctypes.CDLL, status: int, edition: str) -> TextPolicyError:
    """The error for an edition `lib` does not install, with the editions it does."""
    installed = [entry["id"] for entry in _editions(lib)]
    return TextPolicyError(
        status,
        f"this library does not install edition {edition!r}; it installs {', '.join(installed) or 'no edition'}",
        requested_edition=edition,
        installed_editions=installed,
    )


def _bytes_arg(data: bytes) -> tuple[Any, int]:
    """A ctypes buffer and length for `data`; `NULL` for no bytes."""
    return ((ctypes.c_uint8 * len(data)).from_buffer_copy(data) if data else None), len(data)


def _id_arg(value: object, kind: str) -> tuple[Any, int]:
    if not isinstance(value, str):
        raise TypeError(f"{kind} must be str, got {type(value).__name__}")
    return _bytes_arg(value.encode("utf-8", "surrogatepass"))


def _choice(table: dict[str, int], value: object, kind: str) -> int:
    if not isinstance(value, str):
        raise TypeError(f"{kind} must be str, got {type(value).__name__}")
    if value not in table:
        names = ", ".join(repr(name) for name in table)
        raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"{kind} must be one of {names}, got {value!r}")
    return table[value]


def _check_setter(lib: ctypes.CDLL, builder: Any, status: int, context: str, what: str) -> None:
    """Raise for a builder setter that refused `what`: an ID the library does not know, or a
    setting that makes no policy even alone, with the library's reason."""
    if status == STATUS_UNSUPPORTED:
        raise TextPolicyError(status, f"this library does not know {what}")
    if status == STATUS_POLICY_ERROR:
        message = _read_sized_bytes(
            lambda buf, cap, out_len: lib.tp_policy_builder_message(builder, buf, cap, out_len),
            "tp_policy_builder_message",
        )
        raise TextPolicyError(status, message.decode("utf-8", "replace"))
    _check_status(status, context, what)


def _diagnosed(call: Callable[[Any], int], cap: int = 1024) -> tuple[int, str]:
    """Run `call(diagnostic)`, a pure call that takes a `tp_diagnostic_t *`, and return its status
    and its words, whole: when they did not fit, the call runs once more with the size they need."""
    for _ in range(2):
        buf = (ctypes.c_uint8 * max(cap, 1))()
        diagnostic = _tp_diagnostic_t(
            size=ctypes.sizeof(_tp_diagnostic_t), buf=ctypes.cast(buf, ctypes.POINTER(ctypes.c_uint8)), cap=cap
        )
        status = int(call(ctypes.byref(diagnostic)))
        if diagnostic.status != STATUS_BUFFER_TOO_SMALL:
            break
        cap = diagnostic.len
    words = ""
    if diagnostic.status == STATUS_OK and diagnostic.len:
        words = ctypes.string_at(buf, diagnostic.len).decode("utf-8", "replace")
    return status, words


def _make_policy(
    lib: ctypes.CDLL,
    call: Callable[..., int],
    context: str,
    pinned: bytes | None = None,
) -> _TpPolicyPtr:
    """Run `call(out_policy, diagnostic)`, a call that makes a policy, raising its whole diagnostic
    on a policy error. For the refused pin `pinned`, `call` also takes the `tp_policy_error_t *`
    after `out_policy`, and the error has the kind, the span and the edition the pin names."""
    error = _tp_policy_error_t(size=ctypes.sizeof(_tp_policy_error_t))
    out_policy = _TpPolicyPtr()

    def run(diagnostic: Any) -> int:
        if pinned is None:
            return call(ctypes.byref(out_policy), diagnostic)
        return call(ctypes.byref(out_policy), ctypes.byref(error), diagnostic)

    status, detail = _diagnosed(run)
    if status in (STATUS_POLICY_ERROR, STATUS_UNSUPPORTED) and detail:
        if pinned is None or status != STATUS_POLICY_ERROR:
            raise TextPolicyError(status, detail)
        named = pinned[error.edition_start : error.edition_end].decode("ascii")
        raise TextPolicyError(
            status,
            detail,
            PolicyErrorKind(error.kind),
            (error.start, error.end),
            unavailable=bool(lib.tp_policy_error_is_unavailable(error.kind)),
            requested_edition=named or None,
            installed_editions=[entry["id"] for entry in _editions(lib)] if named else None,
        )
    _check_status(status, context)
    if not out_policy:
        raise TextPolicyError(STATUS_INTERNAL_ERROR, f"{context} returned NULL policy")
    return out_policy


class Policy:
    """Immutable policy handle. Its pinned `tp1:` string, `policy_string`, is the whole policy:
    two policies are equal, and hash alike, when their pinned strings are equal."""

    def __init__(self, lib: ctypes.CDLL, ptr: _TpPolicyPtr) -> None:
        self._lib = lib
        self._free_fn = lib.tp_policy_free
        self._ptr: _TpPolicyPtr | None = ptr
        self._pinned = _read_borrowed_bytes(
            lambda out_p, out_l: lib.tp_policy_string(ptr, out_p, out_l), "tp_policy_string"
        ).decode("ascii")

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, Policy):
            return NotImplemented
        return self._pinned == other._pinned

    def __hash__(self) -> int:
        return hash(self._pinned)

    def __repr__(self) -> str:
        return f"Policy.parse({self._pinned!r})"

    @classmethod
    def parse(
        cls,
        pinned: str | bytes | bytearray | memoryview,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> Policy:
        """Parse a pinned `tp1:` string, as `policy_string` gives it, from a `str` or from its
        bytes as stored, which need not be UTF-8. The string has no line ending: a file that
        `text-inspect --print-policy-string` writes ends in one LF, so remove it first.

        Every other spelling is refused, including a short form such as `prose:any`, with a
        `TextPolicyError` whose `kind` says what is wrong and `span` which bytes show it. Make a
        new policy with `Policy.build`.
        """
        if isinstance(pinned, str):
            data = pinned.encode("utf-8", "surrogatepass")
        elif isinstance(pinned, (bytes, bytearray, memoryview)):
            data = memoryview(pinned).cast("B").tobytes()
        else:
            raise TypeError(f"policy string must be str or bytes, got {type(pinned).__name__}")
        lib = _get_library(lib_path)
        buf, length = _bytes_arg(data)
        return cls(
            lib,
            _make_policy(
                lib,
                lambda out, error, diagnostic: lib.tp_policy_parse(buf, length, out, error, diagnostic),
                "tp_policy_parse",
                data,
            ),
        )

    @classmethod
    def build(
        cls,
        *,
        edition: str,
        repertoire: str | Iterable[str] = "any",
        preset: str | None = None,
        refuse_hidden_deletions: bool = False,
        actions: Mapping[str, str] | None = None,
        limits: Mapping[str, Bounds | Mapping[str, int | None]] | None = None,
        bom: str | None = None,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> Policy:
        """Build a policy under the installed `edition`.

        `repertoire` is `"any"`, the default, or pack IDs such as `["latin-text"]` and/or explicit scalar spans such as `"u2212"` or `"u00b2..u00b3"`. `preset`, such as `"prose"`,
        gives the starting rules; `refuse_hidden_deletions=True` turns every repairing rule that deletes
        default-ignorable or format (`Cf`) characters (`direction-marks`, `paste-debris`,
        `soft-hyphens`, `word-joiners`) into `"reject"` before `actions` runs, leaving substituting
        and whitespace-trimming repairs intact. `actions` then sets each named rule to `"reject"`, `"repair"`
        or `"permit"`, which removes it. `limits` maps a unit (`"bytes"`, `"scalars"`, `"utf16"`
        or `"graphemes"`) to inclusive bounds such as `{"max": 80}`. `bom` is `"text"` or
        `"strip"`, which removes an exact initial signature of the declared encoding; `None`, the
        default, keeps the preset's handling, `"strip"` for `"source"` and `"text"` otherwise.
        """
        if not isinstance(refuse_hidden_deletions, bool):
            raise TypeError(
                f"refuse_hidden_deletions must be a bool, got {type(refuse_hidden_deletions).__name__}"
            )
        for name, value in (("actions", actions), ("limits", limits)):
            if value is not None and not isinstance(value, Mapping):
                raise TypeError(f"{name} must be a mapping, got {type(value).__name__}")
        for unit, bounds in (limits or {}).items():
            if not isinstance(bounds, Mapping):
                raise TypeError(f"{unit} bounds must be a mapping, got {type(bounds).__name__}")
        lib = _get_library(lib_path)
        builder = _TpPolicyBuilderPtr()
        status = lib.tp_policy_builder_new(*_id_arg(edition, "edition"), ctypes.byref(builder))
        if status == STATUS_UNSUPPORTED:
            raise _edition_error(lib, status, edition)
        _check_status(status, "tp_policy_builder_new")

        def check(status: int, context: str, what: str) -> None:
            _check_setter(lib, builder, status, context, what)

        try:
            if preset is not None:
                check(
                    lib.tp_policy_builder_preset(builder, *_id_arg(preset, "preset")),
                    "tp_policy_builder_preset",
                    f"preset {preset!r}",
                )
            if refuse_hidden_deletions:
                check(
                    lib.tp_policy_builder_refuse_hidden_deletions(builder),
                    "tp_policy_builder_refuse_hidden_deletions",
                    "",
                )
            for rule, action in (actions or {}).items():
                check(
                    lib.tp_policy_builder_action(
                        builder, *_id_arg(rule, "rule"), _choice(_ACTIONS, action, "action")
                    ),
                    "tp_policy_builder_action",
                    f"rule {rule!r}",
                )
            if repertoire == "any":
                check(lib.tp_policy_builder_repertoire_any(builder), "tp_policy_builder_repertoire_any", "")
            elif isinstance(repertoire, str):
                raise TextPolicyError(
                    STATUS_INVALID_ARGUMENT,
                    f'repertoire must be "any" or a list of pack IDs, got {repertoire!r}',
                )
            else:
                packs = list(repertoire)
                if not packs:
                    raise TextPolicyError(STATUS_POLICY_ERROR, "select at least one repertoire pack")
                for pack in packs:
                    span = _parse_scalar_span(pack)
                    if span is not None:
                        check(
                            lib.tp_policy_builder_repertoire_scalar_range(builder, span[0], span[1]),
                            "tp_policy_builder_repertoire_scalar_range",
                            f"scalar span {pack!r}",
                        )
                    else:
                        check(
                            lib.tp_policy_builder_repertoire_pack(builder, *_id_arg(pack, "pack")),
                            "tp_policy_builder_repertoire_pack",
                            f"pack {pack!r}",
                        )
            for unit, bounds in (limits or {}).items():
                unknown = set(bounds) - {"min", "max"}
                if unknown:
                    raise TextPolicyError(
                        STATUS_INVALID_ARGUMENT, f"{unit} bounds take min and max, got {sorted(unknown)}"
                    )
                low, high = bounds.get("min"), bounds.get("max")
                check(
                    lib.tp_policy_builder_limit(
                        builder,
                        _choice(_UNITS, unit, "unit"),
                        int(low is not None),
                        0 if low is None else _check_u64(low, f"{unit} min"),
                        int(high is not None),
                        0 if high is None else _check_u64(high, f"{unit} max"),
                    ),
                    "tp_policy_builder_limit",
                    f"{unit} bounds",
                )
            if bom is not None:
                check(lib.tp_policy_builder_bom(builder, _choice(_BOMS, bom, "bom")), "tp_policy_builder_bom", "")
            out = _TpPolicyPtr()
            _check_status(lib.tp_policy_builder_build(builder, ctypes.byref(out)), "tp_policy_builder_build")
            return cls(lib, out)
        finally:
            lib.tp_policy_builder_free(builder)

    def _require_ptr(self) -> _TpPolicyPtr:
        if not self._ptr:
            raise TextPolicyError(STATUS_INVALID_ARGUMENT, "Policy handle is closed")
        return self._ptr

    def close(self) -> None:
        ptr = getattr(self, "_ptr", None)
        if ptr:
            self._ptr = None
            free_fn = getattr(self, "_free_fn", None)
            if free_fn is not None:
                free_fn(ptr)

    def __enter__(self) -> Policy:
        self._require_ptr()
        return self

    def __exit__(self, *args: object) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()

    @property
    def policy_string(self) -> str:
        """The pinned `tp1:` string, with edition and checksum. Equal strings mean equal policies."""
        self._require_ptr()
        return self._pinned

    @property
    def settings(self) -> PolicySettings:
        """What the policy is made of, as the keyword arguments `Policy.build` takes: `edition`,
        `repertoire`, `actions` (the rules that reject or repair), `limits` (the units with a
        bound) and `bom`. `Policy.build(**policy.settings)` makes the same policy again."""
        ptr = self._require_ptr()
        return _read_json(
            lambda buf, cap, out_len: self._lib.tp_policy_settings_json(ptr, buf, cap, out_len),
            "tp_policy_settings_json",
        )

    def with_edition(self, edition: str) -> Policy:
        """A new policy with these settings under the installed `edition`, with its own pin.

        Another edition's Unicode data can change decisions, so admit your stored values under the
        new policy before storing its pin. Nothing chooses an edition for you: an edition the
        library does not install raises `UNSUPPORTED` with `requested_edition` and
        `installed_editions`.
        """
        ptr = self._require_ptr()
        lib = self._lib
        buf, length = _id_arg(edition, "edition")
        try:
            return Policy(
                lib,
                _make_policy(
                    lib,
                    lambda out, diagnostic: lib.tp_policy_with_edition(ptr, buf, length, out, diagnostic),
                    "tp_policy_with_edition",
                ),
            )
        except TextPolicyError as error:
            if error.status == STATUS_UNSUPPORTED:
                raise _edition_error(lib, error.status, edition) from None
            raise

    def options_for_input(self, max_input_bytes: int) -> Options:
        """The caps for admitting inputs of up to `max_input_bytes` bytes under this policy, two
        per UTF-16 code unit: `Options.for_max_input`'s, with an output cap of one and a half
        times the input, rounded down, for a policy that repairs nothing. Size it from what the field takes, never from the input at hand;
        a longer input raises `INPUT_TOO_LARGE` with `resource`, `limit` and `actual`."""
        _check_u64(max_input_bytes, "max_input_bytes")
        out = Options()
        status = self._lib.tp_policy_options_for_input(
            self._require_ptr(), ctypes.c_uint64(max_input_bytes), ctypes.byref(out)
        )
        _check_status(status, "tp_policy_options_for_input")
        return out

    def options_for_text(self, max_code_points: int) -> Options:
        """The caps for admitting a `str` of up to `max_code_points` code points, `len(value)`:
        the length a form field allows, counted as Python counts it. A longer `str` raises
        `INPUT_TOO_LARGE` with `unit` `"code_points"`, `limit` `max_code_points` and `actual`
        `len(value)`, before it is copied. Bytes input is capped at four bytes per code point."""
        _check_u64(max_code_points, "max_code_points")
        # A code point passes as one or two UTF-16 code units, two bytes each.
        out = self.options_for_input(min(4 * max_code_points, _U64_MAX))
        ctypes.Structure.__setattr__(out, "max_code_points", max_code_points)
        return out

    def admit(
        self,
        input_data: str | bytes | bytearray | memoryview,
        options: Options,
        *,
        encoding: str | int | None = None,
        diagnostic: bool = False,
    ) -> Accepted | Refused:
        """Admit a `str` or encoded bytes under this policy.

        Returns `Accepted` or `Refused`. Only these carry a decision: on any `TextPolicyError`,
        withhold the text. A `str` passes to the library as UTF-16 code units, and any surrogate
        code point in it is unpaired: the first is refused at ingress as an unpaired high or low
        surrogate, even when a low one follows a high one. Ranges into a `str` (violation
        locations, repair `source`) are code-point indices of `input_data`, with
        `ingress["offset_unit"]` set to `"code_points"`. Bytes are UTF-8 unless `encoding` says otherwise, located in bytes (in
        code units for `"utf-16"`). Repair `surviving` is a code-point range of the
        accepted text whatever the input; `before` counts UTF-8 bytes of the repair pass's
        input. `diagnostic=True` asks a refusal at the candidate or the output to keep the
        refused text at that stage, as evidence, never as accepted text. A call that needs more
        than a cap in `options` raises `TextPolicyError` with `STATUS_INPUT_TOO_LARGE` (checked
        before the input is copied), `STATUS_OUTPUT_CAPACITY` or `STATUS_STORAGE_CAPACITY`.
        """
        ptr = self._require_ptr()
        _check_options(options)
        lib = self._lib
        units, enc, buf, length = _input_buffer(input_data, encoding, options)
        keep = int(bool(diagnostic))
        out = _TpAdmissionPtr()
        if units:
            status = lib.tp_admit_utf16(ptr, buf, length, ctypes.byref(options), keep, ctypes.byref(out))
        else:
            status = lib.tp_admit_bytes(ptr, int(enc), buf, length, ctypes.byref(options), keep, ctypes.byref(out))
        _check_capacity(status, options)
        _check_status(status, "tp_admit")
        try:
            return _read_admission(lib, out, input_data if isinstance(input_data, str) else None)
        finally:
            lib.tp_admission_free(out)

    def admit_many(
        self,
        values: Iterable[str | bytes | bytearray | memoryview],
        options: Options,
        *,
        encoding: str | int | None = None,
        diagnostic: bool = False,
    ) -> list[Accepted | Refused | TextPolicyError]:
        """Experimental: admit every value of `values` in one library call, with one `options`,
        `encoding` and `diagnostic` for all.

        Returns a list with one item per value, in order: what `admit(value, options,
        encoding=encoding, diagnostic=diagnostic)` returns, or the `TextPolicyError` it would
        raise, unraised, so a value over a cap or refused changes no other value's result. Only an
        `Accepted` item carries accepted text; an error item has no `outcome`, so code that reads
        one as a result fails instead of accepting. The caps apply to each value, not to their
        total, and every value and result is held until the call returns. Raises before admitting
        anything when the call itself is wrong: `TypeError` for `values` that are one `str` or
        bytes rather than a collection of them, a value that is not a `str` or bytes, or `options`
        that are not `Options`; `INVALID_ARGUMENT` for an unknown encoding or a closed policy;
        `UNSUPPORTED` when the library has no experimental tier `EXPERIMENTAL_ABI_VERSION`.
        """
        ptr = self._require_ptr()
        lib = self._lib
        x = _tier(lib)
        _check_options(options)
        if encoding is not None:
            _normalize_encoding(encoding)
        if isinstance(values, (str, bytes, bytearray, memoryview)):
            raise TypeError("values must be a collection of values, such as a list; admit takes one value")
        values = list(values)
        results: list[Accepted | Refused | TextPolicyError | None] = [None] * len(values)
        # The values the library admits: their places in `values`, their encodings, offsets and
        # lengths in units within one buffer, each at an even offset for UTF-16 code units.
        admitted: list[tuple[int, int, int, int]] = []
        parts: list[bytes | memoryview] = []
        size = 0
        for index, value in enumerate(values):
            try:
                units, enc, raw = _input_raw(value, encoding, options)
            except TextPolicyError as error:
                results[index] = error
                continue
            admitted.append((index, int(enc), size, len(raw) // 2 if units else len(raw)))
            parts.append(raw)
            size += len(raw) + len(raw) % 2
            if len(raw) % 2:
                parts.append(b"\0")
        if admitted:
            data = (ctypes.c_uint16 * (size // 2)).from_buffer_copy(b"".join(parts))
            base = ctypes.addressof(data)
            table = bytearray(len(admitted) * _INPUT_ENTRY.size)
            for slot, (_, enc, start, length) in enumerate(admitted):
                _INPUT_ENTRY.pack_into(table, slot * _INPUT_ENTRY.size, enc, base + start if length else 0, length)
            count = len(admitted)
            handles = (_TpAdmissionPtr * count)()
            statuses = (ctypes.c_uint32 * count)()
            status = x.admit_many(
                ptr,
                (_tp_input_t * count).from_buffer(table),
                count,
                ctypes.byref(options),
                int(bool(diagnostic)),
                handles,
                statuses,
            )
            _check_status(status, "tp_admit_many")
            try:
                for (index, *_), handle, failed in zip(admitted, handles, statuses):
                    if failed != STATUS_OK:
                        results[index] = _capacity_error(failed, options) or _status_error(failed, "tp_admit")
                        continue
                    value = values[index]
                    try:
                        results[index] = _read_admission(lib, handle, value if isinstance(value, str) else None)
                    except TextPolicyError as error:
                        results[index] = error
            finally:
                for handle in handles:
                    if handle:
                        lib.tp_admission_free(handle)
        return cast(list[Accepted | Refused | TextPolicyError], results)

    def check(
        self,
        input_data: str | bytes | bytearray | memoryview,
        options: Options,
        *,
        encoding: str | int | None = None,
    ) -> Checked:
        """Experimental: admit `input_data` and give what a form shows, in one call: whether the
        policy accepted it, the accepted text, each finding of a refusal in words, and what a pass
        changed. It gives what `admit` and `clean` with the recipe `tx-experimental-1:EDITION:`
        give one at a time, with ranges and `ingress` as `admit` gives them; each message's words
        are the refusal's `descriptions` followed by the text before the finding on its line, which
        only this call, holding the input, can quote. The input, the encoding and the caps raise as
        in `admit`; a library without this binding's experimental tier raises `UNSUPPORTED`."""
        ptr = self._require_ptr()
        lib = self._lib
        x = _tier(lib)
        _check_options(options)
        units, enc, buf, length = _input_buffer(input_data, encoding, options)

        def call(b: Any, c: int, n: Any) -> int:
            if units:
                status = x.check_utf16(ptr, buf, length, ctypes.byref(options), b, c, n)
            else:
                status = x.check_bytes(ptr, int(enc), buf, length, ctypes.byref(options), b, c, n)
            _check_capacity(status, options)
            return int(status)

        record = _read_json(call, "tp_check")
        if isinstance(input_data, str):
            _locate_input_in_code_points(record, input_data)
        if record["changes"]:
            _to_code_points([change["output"] for change in record["changes"]], record["text"], _NON_ASCII, _utf8_width)
        return Checked(**record)

    def clean(
        self,
        recipe: str,
        input_data: str | bytes | bytearray | memoryview,
        options: Options,
        *,
        encoding: str | int | None = None,
    ) -> Cleaned | MalformedInput:
        """Experimental: run `recipe`, a recipe's text form such as
        `"tx-experimental-1:u18.0r1:remove=U+0003"`, over a `str` or encoded
        bytes, then admit the whole proposed text under this policy.

        Returns `Cleaned`, whose `admission` is `Accepted` or `Refused` as `admit` gives them,
        with ranges in code points of the proposed text; or `MalformedInput` for a malformed
        input, which no recipe ran over. A change's `original` counts the input as `admit` does.
        Raises `TextPolicyError` with `POLICY_ERROR` and the reason for a recipe that does not
        parse, `UNSUPPORTED` for a recipe edition the library does not install (with
        `requested_edition` and `installed_editions`) or an operation it cannot run, and
        `INVALID_ARGUMENT` for a recipe under another edition than the policy's. The input and
        the caps raise as in `admit`.
        """
        return _run_recipe(self._lib, self._require_ptr(), recipe, input_data, options, encoding)


def inspect(
    edition: str,
    input_data: str | bytes | bytearray | memoryview,
    options: Options,
    *,
    encoding: str | int | None = None,
    rules: Sequence[str] | None = None,
    packs: bool = True,
    occurrences: int = 0,
    occurrences_per_feature: int = 0,
    characters: int = 0,
    skip_plain_whitespace: bool = False,
    scalars: int = 0,
    lib_path: str | os.PathLike[str] | None = None,
) -> Inspection | InvalidEncoding:
    """Count what a `str` or encoded bytes contains under the installed `edition`, with no
    policy. Experimental: the result has the format `INSPECTION_FORMAT`.

    Scalar properties and scripts are always counted. `rules` names the rules whose matches are
    counted, such as `["controls"]`; `None` counts every rule and `[]` none. `packs` also counts
    each pack's repertoire matches. Each rule and pack counted runs a matcher over the text.
    `occurrences` and `occurrences_per_feature` keep that many occurrences in all and of each
    feature, and `characters` that many characters with an inspection class;
    `skip_plain_whitespace` leaves U+0020 and U+000A out of them. `scalars` keeps the facts of
    the text's lowest `scalars` distinct scalars (none by default, and then `Inspection.scalars`
    is None). Each kept list has its exact `total` and `truncated`; counts never depend on what
    is kept. Locations follow `Policy.admit`: code-point indices for a `str`.

    Returns `Inspection`, or `InvalidEncoding` for a malformed input. Raises `TextPolicyError`
    with `STATUS_UNSUPPORTED` when the library has no experimental tier `EXPERIMENTAL_ABI_VERSION`
    or writes another inspection format than this binding reads (before calling its inspection),
    for an edition it does not install or a rule ID it does not know; the caps in `options` raise
    as in `Policy.admit`.
    """
    lib = _get_library(lib_path)
    x = _check_inspection(lib)
    _check_options(options)
    if rules is not None and (isinstance(rules, str) or not all(isinstance(rule, str) for rule in rules)):
        raise TypeError("rules must be a sequence of rule ID strings or None")
    units, enc, buf, length = _input_buffer(input_data, encoding, options)
    rule_buf, rule_len = _bytes_arg(",".join(rules or ()).encode("utf-8", "surrogatepass"))
    request = _tp_inspection_request_t(
        occurrences=_check_u32(occurrences, "occurrences"),
        occurrences_per_feature=_check_u32(occurrences_per_feature, "occurrences_per_feature"),
        characters=_check_u32(characters, "characters"),
        scalars=_check_u32(scalars, "scalars"),
        every_rule=int(rules is None),
        packs=int(bool(packs)),
        skip_plain_whitespace=int(bool(skip_plain_whitespace)),
        rules=ctypes.cast(rule_buf, ctypes.POINTER(ctypes.c_uint8)) if rule_buf is not None else None,
        rules_len=rule_len,
    )
    edition_buf, edition_len = _id_arg(edition, "edition")
    out = _TpInspectionPtr()
    if units:
        status = x.inspect_utf16(
            edition_buf, edition_len, buf, length, ctypes.byref(request), ctypes.byref(options), ctypes.byref(out)
        )
    else:
        status = x.inspect_bytes(
            edition_buf,
            edition_len,
            int(enc),
            buf,
            length,
            ctypes.byref(request),
            ctypes.byref(options),
            ctypes.byref(out),
        )
    if status == STATUS_UNSUPPORTED:
        if edition not in (entry["id"] for entry in _editions(lib)):
            raise _edition_error(lib, status, edition)
        raise TextPolicyError(status, f"this library does not know a rule in {list(rules or ())!r}")
    _check_capacity(status, options)
    _check_status(status, "tp_inspect")
    try:
        record = _read_json(lambda b, c, n: x.inspection_json(out, b, c, n), "tp_inspection_json")
        if isinstance(input_data, str):
            _locate_input_in_code_points(record, input_data)
        outcome = x.inspection_outcome(out)
        if outcome == INSPECTION_COMPLETE:
            return Inspection(**record)
        if outcome == INSPECTION_INVALID_ENCODING:
            return InvalidEncoding(**record)
        raise TextPolicyError(STATUS_INTERNAL_ERROR, f"tp_inspection_outcome returned {outcome}")
    finally:
        x.inspection_free(out)


def review(
    edition: str,
    input_data: str | bytes | bytearray | memoryview,
    options: Options,
    *,
    encoding: str | int | None = None,
    medium: Literal["file", "string"] = "string",
    shown: int = 64,
    lib_path: str | os.PathLike[str] | None = None,
) -> Review | InvalidReview:
    """Classify what in a `str` or encoded bytes deserves a reader's attention with `review`,
    under the installed `edition`, with no policy. Experimental: the result has the format
    `INSPECTION_FORMAT`.

    `medium` is `"string"` (the default) for a copied or typed text, where a leading U+FEFF is
    hidden spacing that warns, or `"file"`, where it is the file's signature. `shown` bounds the
    locations kept (64 unless given); every count stays exact. Locations follow `Policy.admit`:
    code-point indices for a `str`.

    Returns `Review`, or `InvalidReview` for a malformed input. A review that cannot finish
    raises `TextPolicyError` with `STATUS_INPUT_TOO_LARGE`, `STATUS_OUTPUT_CAPACITY` or
    `STATUS_STORAGE_CAPACITY` and gives no result, so an unfinished review never reads as clear:
    say the text was not checked. Raises `STATUS_UNSUPPORTED` as `inspect` does, and
    `STATUS_INVALID_ARGUMENT` for another medium; the encoding and the caps raise as in
    `Policy.admit`.
    """
    lib = _get_library(lib_path)
    x = _check_inspection(lib)
    _check_options(options)
    if not isinstance(medium, str):
        raise TypeError(f'medium must be "file" or "string", got {type(medium).__name__}')
    if medium not in _MEDIUMS:
        raise TextPolicyError(STATUS_INVALID_ARGUMENT, f'medium must be "file" or "string", got {medium!r}')
    shown_count = _check_u32(shown, "shown")
    units, enc, buf, length = _input_buffer(input_data, encoding, options)
    edition_buf, edition_len = _id_arg(edition, "edition")
    out = ctypes.POINTER(_TpReview)()
    if units:
        status = x.review_utf16(
            edition_buf, edition_len, buf, length, _MEDIUMS[medium], shown_count, ctypes.byref(options), ctypes.byref(out)
        )
    else:
        status = x.review_bytes(
            edition_buf,
            edition_len,
            int(enc),
            buf,
            length,
            _MEDIUMS[medium],
            shown_count,
            ctypes.byref(options),
            ctypes.byref(out),
        )
    if status == STATUS_UNSUPPORTED and edition not in (entry["id"] for entry in _editions(lib)):
        raise _edition_error(lib, status, edition)
    _check_capacity(status, options)
    _check_status(status, "tp_review")
    try:
        record = _read_json(lambda b, c, n: x.review_json(out, b, c, n), "tp_review_json")
        if isinstance(input_data, str):
            _locate_input_in_code_points(record, input_data)
        outcome = x.review_outcome(out)
        if record.get("outcome") != _REVIEW_OUTCOME_NAMES.get(outcome) or record.get("format") != INSPECTION_FORMAT:
            raise TextPolicyError(
                STATUS_INTERNAL_ERROR,
                f"tp_review_outcome returned {outcome} for a {record.get('outcome')!r} review in {record.get('format')!r}",
            )
        if outcome == REVIEW_INVALID_ENCODING:
            del record["outcome"]
            return InvalidReview(**record)
        record["outcome"] = ReviewOutcome(outcome)
        return Review(**record)
    finally:
        x.review_free(out)


def _read_admission(lib: ctypes.CDLL, out: Any, located_in: str | None, utf8: bool = False) -> Accepted | Refused:
    """The result the admission handle `out` holds. Its ranges into the admitted text count code
    points of `located_in` when it is given: the library counts them in UTF-16 code units of it,
    or in UTF-8 bytes when `utf8`. A refusal's findings and their context-free descriptions come
    from the refusal alone, through the experimental table when the library has one."""
    record = _read_json(lambda b, c, n: lib.tp_admission_json(out, b, c, n), "tp_admission_json")
    if located_in is not None:
        _locate_input_in_code_points(record, located_in, utf8)
    outcome = lib.tp_admission_outcome(out)
    if outcome == OUTCOME_PASS:
        accepted = _read_borrowed_bytes(
            lambda p, n: lib.tp_admission_accepted_utf8(out, p, n), "tp_admission_accepted_utf8"
        ).decode("utf-8")
        _locate_surviving_in_code_points(record["repairs"], accepted)
        return Accepted(text=accepted, **record)
    if outcome == OUTCOME_REFUSE:
        findings = None
        descriptions = None
        x = lib.experimental
        if x is not None:
            findings = _read_json(lambda b, c, n: x.admission_findings_json(out, b, c, n), "tp_admission_findings_json")
            count = ctypes.c_size_t(0)
            _check_status(x.admission_finding_count(out, ctypes.byref(count)), "tp_admission_finding_count")
            descriptions = [
                _read_sized_bytes(
                    lambda b, c, n, index=index: x.admission_finding_describe(out, index, b, c, n),
                    "tp_admission_finding_describe",
                    256,
                ).decode("utf-8")
                for index in range(count.value)
            ]
            if located_in is not None:
                _locate_input_in_code_points(findings, located_in, utf8)
        return Refused(
            at=record["at"],
            counts=record["counts"],
            ingress=record["ingress"],
            violations=_kept(record["violations"]),
            diagnostic=record.get("diagnostic"),
            findings=findings,
            descriptions=descriptions,
        )
    raise TextPolicyError(STATUS_INTERNAL_ERROR, f"tp_admission_outcome returned {outcome}")


def transform(
    recipe: str,
    input_data: str | bytes | bytearray | memoryview,
    options: Options,
    *,
    encoding: str | int | None = None,
    lib_path: str | os.PathLike[str] | None = None,
) -> Transformed | MalformedInput:
    """Experimental: run `recipe`, a recipe's text form such as
    `"tx-experimental-1:u18.0r1:remove=U+0003"`, over a `str` or encoded bytes,
    with no policy.

    Returns `Transformed`, whose `proposed` text is no accepted text: admit it, or use
    `Policy.clean`, before storing it. Returns `MalformedInput` for a malformed input, which no
    recipe ran over. A change's `original` counts the input as `Policy.admit` does, and its
    `output` code points of `proposed`. Raises as `Policy.clean` does.
    """
    return _run_recipe(_get_library(lib_path), None, recipe, input_data, options, encoding)


def _run_recipe(
    lib: ctypes.CDLL,
    policy: _TpPolicyPtr | None,
    recipe: str,
    input_data: str | bytes | bytearray | memoryview,
    options: Options,
    encoding: str | int | None,
) -> Any:
    """Run `recipe` over `input_data` and, with `policy`, admit the proposed text under it."""
    x = _tier(lib)
    _check_options(options)
    recipe_buf, recipe_len = _id_arg(recipe, "recipe")
    units, enc, buf, length = _input_buffer(input_data, encoding, options)
    out = _TpCleaningPtr()

    def run(diagnostic: Any) -> int:
        tail = (ctypes.byref(options), ctypes.byref(out), diagnostic)
        if policy is None:
            if units:
                return x.transform_utf16(recipe_buf, recipe_len, buf, length, *tail)
            return x.transform_bytes(recipe_buf, recipe_len, int(enc), buf, length, *tail)
        if units:
            return x.clean_utf16(policy, recipe_buf, recipe_len, buf, length, *tail)
        return x.clean_bytes(policy, recipe_buf, recipe_len, int(enc), buf, length, *tail)

    status, words = _diagnosed(run)
    if status == STATUS_UNSUPPORTED:
        named = recipe.split(":", 2)
        if len(named) == 3 and named[1] not in (entry["id"] for entry in _editions(lib)):
            raise _edition_error(lib, status, named[1])
    if words:
        raise TextPolicyError(status, words)
    _check_capacity(status, options)
    _check_status(status, "tp_transform" if policy is None else "tp_clean")
    try:
        record = _read_json(lambda b, c, n: x.cleaning_json(out, b, c, n), "tp_cleaning_json")
        if isinstance(input_data, str):
            _locate_input_in_code_points(record, input_data)
        outcome = x.cleaning_outcome(out)
        if outcome == CLEANING_INVALID_ENCODING:
            return MalformedInput(**record)
        if outcome != CLEANING_COMPLETE:
            raise TextPolicyError(STATUS_INTERNAL_ERROR, f"tp_cleaning_outcome returned {outcome}")
        proposed = _read_borrowed_bytes(
            lambda p, n: x.cleaning_proposed_utf8(out, p, n), "tp_cleaning_proposed_utf8"
        ).decode("utf-8")
        changes = record["changes"]
        if policy is None:
            _to_code_points([change["output"] for change in changes], proposed, _NON_ASCII, _utf8_width)
            return Transformed(proposed=proposed, **record)
        admission = _read_admission(lib, x.cleaning_admission(out), proposed, utf8=True)
        if changes is not None and isinstance(admission, Accepted):
            _to_code_points([change["output"] for change in changes], admission.text, _NON_ASCII, _utf8_width)
        return Cleaned(proposed=proposed, admission=admission, **record)
    finally:
        x.cleaning_free(out)


def _tier(lib: ctypes.CDLL) -> Any:
    """`lib`'s table of experimental tier `EXPERIMENTAL_ABI_VERSION`; raise `UNSUPPORTED` without one."""
    if lib.experimental is None:
        raise TextPolicyError(
            STATUS_UNSUPPORTED,
            f"the library has no experimental tier {EXPERIMENTAL_ABI_VERSION}, which this binding uses",
        )
    return lib.experimental


def _check_inspection(lib: ctypes.CDLL) -> Any:
    """`lib`'s experimental table, when it writes the inspection format this binding reads; raise
    `UNSUPPORTED` otherwise."""
    x = _tier(lib)
    tag = _read_borrowed_bytes(x.inspection_format, "tp_inspection_format").decode("utf-8", "replace")
    if tag != INSPECTION_FORMAT:
        raise TextPolicyError(
            STATUS_UNSUPPORTED,
            f"the library writes inspection format {tag!r}; this binding reads {INSPECTION_FORMAT!r}",
        )
    return x


_MEDIUMS = {"file": 1, "string": 2}
"""`TP_MEDIUM_FILE` and `TP_MEDIUM_STRING`: where a reviewed text came from."""
_REVIEW_OUTCOME_NAMES = {REVIEW_CLEAR: "clear", REVIEW_ATTENTION: "attention", REVIEW_INVALID_ENCODING: "invalid"}
"""The review document's own word for each outcome the library reports."""
_SUPPLEMENTARY = re.compile("[\U00010000-\U0010ffff]")
_NON_ASCII = re.compile("[^\x00-\x7f]")


def _utf16_width(ch: str) -> int:
    return 2


def _utf8_width(ch: str) -> int:
    code = ord(ch)
    return 2 if code < 0x800 else 3 if code < 0x10000 else 4


def _encoded_widths(utf8: bool) -> tuple[re.Pattern[str], Callable[[str], int]]:
    """The code points that take more than one unit, and how many, in UTF-8 or in UTF-16."""
    return (_NON_ASCII, _utf8_width) if utf8 else (_SUPPLEMENTARY, _utf16_width)


def _to_code_points(
    spans: list[list[int]], text: str, wide: re.Pattern[str], width: Callable[[str], int]
) -> None:
    """Move in place every offset of `spans`, which count units of an encoding of `text`, to the
    code-point index `text[start:end]` uses. `wide` finds the code points that take more than one
    unit, and `width` says how many.

    One pass over those code points, up to the last offset, with one entry per offset.
    """
    if not spans or text.isascii():
        return
    slots = sorted(((span[i], span, i) for span in spans for i in (0, 1)), key=lambda slot: slot[0])
    chars = wide.finditer(text)
    pending = next(chars, None)
    extra = 0  # Units beyond one of the wide code points before `pending`.
    for offset, span, i in slots:
        while pending is not None:
            start = pending.start() + extra
            size = width(pending.group())
            if start + size > offset:
                if start < offset:
                    raise TextPolicyError(STATUS_INTERNAL_ERROR, f"location {offset} splits a code point")
                break
            extra += size - 1
            pending = next(chars, None)
        span[i] = offset - extra


def _input_spans(record: dict[str, Any]) -> list[list[int]]:
    """Every range of a record into the input: locations (of findings and their edited characters
    too, and of a review with its odd letters), repair sources, changes' originals, check messages' spans and a consumed signature."""
    spans: list[list[int]] = []

    def add(location: dict[str, Any]) -> None:
        if "span" in location:
            spans.append(location["span"])
        spans.extend(location.get("spans", ()))

    ingress = record.get("ingress")
    if ingress is not None and ingress["consumed_signature"] is not None:
        spans.append(ingress["consumed_signature"])
    for repair in record.get("repairs", ()):
        add(repair["source"])
    for key in ("violations", "occurrences", "characters"):
        for item in record.get(key, {}).get("items", ()):
            add(item["location"])
    for found in record.get("locations", {}).get("items", ()):
        spans.append(found["span"])
        if found["word"] is not None:
            spans.extend(letter["span"] for letter in found["word"]["odd"]["items"])
    for finding in record.get("items", ()):
        add(finding["location"])
        if finding["edited"] is not None:
            add(finding["edited"]["location"])
    for change in record.get("changes") or ():
        spans.append(change["original"])
    for message in record.get("messages", ()):
        if message["span"] is not None:
            spans.append(message["span"])
    if "location" in record:
        add(record["location"])
    return spans


def _locate_input_in_code_points(record: dict[str, Any], text: str, utf8: bool = False) -> None:
    """Rewrite in place the ranges of a record into the `str` `text`, which the library read as
    UTF-16, or as UTF-8 when `utf8`, as the code-point indices `text[start:end]` uses. Each code
    point of a `str` takes one UTF-16 unit, a surrogate included, and one above U+FFFF two."""
    ingress = record.get("ingress")
    if ingress is not None:
        ingress["offset_unit"] = "code_points"
    _to_code_points(_input_spans(record), text, *_encoded_widths(utf8))


def _locate_surviving_in_code_points(repairs: list[dict[str, Any]], accepted: str) -> None:
    """Rewrite in place each repair's `surviving`, which the library counts in UTF-8 bytes of the
    accepted text, as code-point indices of `accepted`. `before` counts UTF-8 bytes of a repair
    pass's input, which the caller never holds, and stays as it is."""
    surviving = [repair["surviving"] for repair in repairs if repair["surviving"] is not None]
    _to_code_points(surviving, accepted, _NON_ASCII, _utf8_width)


def _check_capacity(status: int, options: Options) -> None:
    """Raise a library's output or storage cap failure with its resource and maximum."""
    error = _capacity_error(status, options)
    if error is not None:
        raise error


def _capacity_error(status: int, options: Options) -> TextPolicyError | None:
    """A library's output or storage cap failure with its resource and maximum, or None."""
    resource = {STATUS_OUTPUT_CAPACITY: "output", STATUS_STORAGE_CAPACITY: "storage"}.get(status)
    if resource is None:
        return None
    limit = options.output_bytes if resource == "output" else options.storage_bytes
    return TextPolicyError(
        status,
        f"no decision: the call needs more {resource} than its {limit}-byte cap",
        resource=resource,  # type: ignore[arg-type]
        limit=limit,
        actual=limit + 1,
        actual_exact=False,
        unit="bytes",
    )


def catalogue(lib_path: str | os.PathLike[str] | None = None) -> Catalogue:
    """The shared catalogue: installed editions, presets, packs, rules with whether each can
    repair, units, the checks a refusal can leave unrun, and for each rule and reason a
    one-line English explanation and a suggested next step. The words can change in any
    release; key your own translations by the IDs."""
    lib = _get_library(lib_path)
    result: Catalogue = _read_json(lambda b, c, n: lib.tp_catalogue_json(b, c, n), "tp_catalogue_json")
    return result


def explain(reason_id: str, lib_path: str | os.PathLike[str] | None = None) -> tuple[str, str] | None:
    """`(explanation, next_step)` for a rule ID, a reason ID such as a finding reason's `id`, or a
    `review` reason: what was found and what the person who entered the text can do. None for
    an ID this library does not know, such as one from a later release: show the ID as it is."""
    if not isinstance(reason_id, str):
        raise TypeError(f"reason_id must be a str, got {type(reason_id).__name__}")
    lib = _get_library(lib_path)
    data = reason_id.encode("utf-8")
    explanation, explanation_len = ctypes.POINTER(ctypes.c_uint8)(), ctypes.c_size_t()
    next_step, next_step_len = ctypes.POINTER(ctypes.c_uint8)(), ctypes.c_size_t()
    status = lib.tp_explain(
        *_bytes_arg(data),
        ctypes.byref(explanation),
        ctypes.byref(explanation_len),
        ctypes.byref(next_step),
        ctypes.byref(next_step_len),
    )
    if status == STATUS_UNSUPPORTED:
        return None
    _check_status(status, "tp_explain")
    return (
        ctypes.string_at(explanation, explanation_len.value).decode("utf-8"),
        ctypes.string_at(next_step, next_step_len.value).decode("utf-8"),
    )


def scalar_labels(edition: str, text: str, lib_path: str | os.PathLike[str] | None = None) -> list[str]:
    """Each code point of `text` as `U+XXXX NAME`, with its name under the installed `edition`,
    such as `["U+0065 LATIN SMALL LETTER E", "U+0301 COMBINING ACUTE ACCENT"]` for `"e\u0301"`:
    a way to show a change whose removed and replacement texts look alike. A scalar without a name
    gets a label such as `PRIVATE USE`, and a surrogate, or any scalar in a build without names,
    only its `U+XXXX`. Experimental: raises `UNSUPPORTED` when the library has no experimental
    tier `EXPERIMENTAL_ABI_VERSION`."""
    if not isinstance(edition, str):
        raise TypeError(f"edition must be a str, got {type(edition).__name__}")
    if not isinstance(text, str):
        raise TypeError(f"text must be a str, got {type(text).__name__}")
    lib = _get_library(lib_path)
    x = _tier(lib)
    edition_arg = _bytes_arg(edition.encode("utf-8", "surrogatepass"))
    labels = []
    for ch in text:
        code = f"U+{ord(ch):04X}"
        if 0xD800 <= ord(ch) <= 0xDFFF:
            labels.append(code)
            continue
        try:
            name = _read_sized_bytes(
                lambda b, c, n, scalar=ord(ch): x.scalar_name(*edition_arg, scalar, b, c, n), "tp_scalar_name", 128
            ).decode("ascii")
        except TextPolicyError as error:
            if error.status == STATUS_UNSUPPORTED:
                raise _edition_error(lib, error.status, edition) from None
            raise
        labels.append(code if name == code else f"{code} {name}")
    return labels


def format_violation(violation: FieldViolation) -> str:
    """`LINE:COLUMN (bytes START-END): MESSAGE [ID]`, or `MESSAGE [ID]` for the whole field: the
    form every binding's adapter writes a violation in."""
    where = ""
    if violation["line"] is not None and violation["bytes"] is not None:
        start, end = violation["bytes"]
        where = f"{violation['line']}:{violation['column']} (bytes {start}-{end}): "
    return f"{where}{violation['message']} [{violation['id']}]"


class FieldRefused(ValueError):
    """Experimental: a `TextPolicy` field refused a value. `violations` lists each finding as a
    `FieldViolation`; the message has one line for each, as `format_violation` writes it."""

    def __init__(self, violations: list[FieldViolation]) -> None:
        self.violations = violations
        super().__init__("\n".join(format_violation(violation) for violation in violations))


class TextPolicy:
    """Experimental: one field's pinned policy as a validator, for validation libraries.

    `TextPolicy(pinned, max_input=N)` reads the pinned `tp1:` string once (a short form is
    refused) and caps values at `N` code points. Calling it with a `str` returns the accepted
    text, repairs applied, the only text to store, or raises `FieldRefused`. In Pydantic v2,
    `Annotated[str, TextPolicy(pinned, max_input=N)]` validates a field the same way and reports
    a refusal as one `text_policy` error at the field, every finding a line of its message and a
    record in its `ctx["violations"]`; the binding imports nothing from Pydantic until Pydantic
    asks it for a schema.

    A pass costs one admission; only a refusal runs `Policy.check` for the words.
    """

    def __init__(
        self, pinned: str, *, max_input: int, lib_path: str | os.PathLike[str] | None = None
    ) -> None:
        self.policy = Policy.parse(pinned, lib_path)
        self.options = self.policy.options_for_text(max_input)

    def __repr__(self) -> str:
        return f"TextPolicy({self.policy.policy_string!r}, max_input={self.options.max_code_points})"

    def __call__(self, value: str) -> str:
        try:
            result = self.policy.admit(value, self.options)
        except TextPolicyError as error:
            if error.status != STATUS_INPUT_TOO_LARGE:
                raise
            message = f"is too long to check (more than {error.limit} code points)"
            raise FieldRefused(
                [FieldViolation(id="input-too-large", message=message, next_step="", line=None, column=None, bytes=None, span=None)]
            ) from None
        if isinstance(result, Accepted):
            return result.text
        checked = self.policy.check(value, self.options)
        raise FieldRefused([_field_violation(value, message) for message in checked.messages])

    def __get_pydantic_core_schema__(self, source: Any, handler: Any) -> Any:
        from pydantic_core import PydanticCustomError, core_schema

        def validate(value: str) -> str:
            try:
                return self(value)
            except FieldRefused as refused:
                # Pydantic keeps one error per validator: every finding is in its message and,
                # as records, in its context.
                raise PydanticCustomError(
                    "text_policy", "{message}", {"message": str(refused), "violations": refused.violations}
                ) from None

        return core_schema.no_info_after_validator_function(validate, handler(source))


def _field_violation(value: str, message: CheckMessage) -> FieldViolation:
    span = message["span"]
    if span is None:
        return FieldViolation(
            id=message["id"], message=message["text"], next_step=message["next_step"],
            line=None, column=None, bytes=None, span=None,
        )
    start, end = span
    before = value[:start]
    line_start = before.rfind("\n") + 1
    byte_start = len(before.encode("utf-8", "surrogatepass"))
    byte_end = byte_start + len(value[start:end].encode("utf-8", "surrogatepass"))
    return FieldViolation(
        id=message["id"], message=message["text"], next_step=message["next_step"],
        line=before.count("\n") + 1, column=start - line_start + 1,
        bytes=[byte_start, byte_end], span=[start, end],
    )


def utf16_range(value: str, start: int, end: int) -> tuple[int, int]:
    """The code-point range `[start, end)` of `value`, as the ranges of a `str` count, in UTF-16
    code units: the range a browser's `textarea.setSelectionRange(start, end)` takes, since a
    code point above U+FFFF takes two units. Needs no library."""
    if not isinstance(value, str):
        raise TypeError(f"value must be a str, got {type(value).__name__}")
    for name, index in (("start", start), ("end", end)):
        if not isinstance(index, int) or isinstance(index, bool):
            raise TypeError(f"{name} must be an int, got {type(index).__name__}")
    if not 0 <= start <= end <= len(value):
        raise TextPolicyError(
            STATUS_INVALID_ARGUMENT, f"[{start}, {end}) is not a range of a str of {len(value)} code points"
        )
    before = len(_SUPPLEMENTARY.findall(value, 0, start))
    return start + before, end + before + len(_SUPPLEMENTARY.findall(value, start, end))


def _check_options(options: Any) -> None:
    if not isinstance(options, Options):
        raise TypeError(
            f"options must be an Options, such as Options.for_max_input(max_input_bytes), got {type(options).__name__}"
        )


def _input_size(input_data: str | memoryview, cap: int | None = None) -> tuple[int, bool]:
    """The bytes `input_data` counts against the input cap, counted without copying it.

    Returns `(size, exact)`. A `str` counts as UTF-16: 2 bytes per code unit, and a scalar above
    U+FFFF takes two units. When `cap` is given and `2 * len(input_data) > cap`, returns that lower
    bound immediately without scanning the string (`exact` is True only when the string is ASCII).
    """
    if isinstance(input_data, memoryview):
        return input_data.nbytes, True
    scalars = len(input_data)
    lower = 2 * scalars
    if cap is not None and lower > cap:
        return lower, input_data.isascii()
    if input_data.isascii() or max(input_data, default="\0") <= "\uffff":
        return lower, True
    return 2 * (scalars + sum(1 for ch in input_data if ch > "\uffff")), True


def _encode_utf16(text: str) -> bytes:
    """`text` as native UTF-16 code units, through its first surrogate code point if it has one.

    Every surrogate code point in a `str` is unpaired, even a high one followed by a low one, so
    the units stop after the first: the library refuses them there as an unpaired surrogate, as
    it would the whole text, since it decodes in order and stops at the first malformed unit.
    """
    codec = "utf-16-le" if sys.byteorder == "little" else "utf-16-be"
    try:
        return text.encode(codec)
    except UnicodeEncodeError as error:
        return text[: error.start + 1].encode(codec, "surrogatepass")


def _copy_input(raw: bytes | memoryview, units: bool) -> Any:
    """A ctypes copy of `raw`, as code units when `units`; `NULL` for no bytes."""
    if units:
        return (ctypes.c_uint16 * (len(raw) // 2)).from_buffer_copy(raw) if raw else None
    return (ctypes.c_uint8 * len(raw)).from_buffer_copy(raw) if raw else None


def _input_buffer(
    input_data: str | bytes | bytearray | memoryview, encoding: str | int | None, options: Options
) -> tuple[bool, Encoding, Any, int]:
    """`(units, encoding, buffer, length)`: a ctypes copy of the input `_input_raw` gives, as
    native UTF-16 code units when `units`, else encoded bytes, and its length in those units."""
    units, enc, raw = _input_raw(input_data, encoding, options)
    return units, enc, _copy_input(raw, units), len(raw) // 2 if units else len(raw)


def _input_raw(
    input_data: str | bytes | bytearray | memoryview, encoding: str | int | None, options: Options
) -> tuple[bool, Encoding, bytes | memoryview]:
    """`(units, encoding, raw)`: the bytes of native UTF-16 code units when `units`, else encoded
    bytes.

    A `str` passes as native UTF-16 code units, and a surrogate code point in it is refused as
    unpaired (see `_encode_utf16`). A `str` longer than `options.max_code_points`, or an input
    longer than the input cap, or than 4294967295 bytes whatever the cap, raises
    `STATUS_INPUT_TOO_LARGE` with its resource, maximum and size before it is encoded or copied.
    """
    data: str | memoryview
    if isinstance(input_data, str):
        if encoding is not None and _normalize_encoding(encoding) != Encoding.UTF16_NATIVE:
            raise TextPolicyError(
                STATUS_INVALID_ARGUMENT,
                'a str passes as UTF-16 code units, encoding "utf-16"; encode it to bytes for another encoding',
            )
        enc = Encoding.UTF16_NATIVE
        data = input_data
    elif isinstance(input_data, (bytes, bytearray, memoryview)):
        enc = _normalize_encoding(encoding)
        data = memoryview(input_data).cast("B")
    else:
        raise TypeError(
            f"input_data must be str, bytes, bytearray, or memoryview, got {type(input_data).__name__}"
        )
    limit = options.max_code_points
    if isinstance(data, str) and limit is not None and len(data) > limit:
        raise TextPolicyError(
            STATUS_INPUT_TOO_LARGE,
            f"input not read: {len(data)} code points, more than the {limit} the field takes",
            resource="input",
            limit=limit,
            actual=len(data),
            actual_exact=True,
            unit="code_points",
        )
    cap = min(options.input_bytes, _CAP_CEILING)
    size, exact = _input_size(data, cap)
    if size > cap:
        shown = f"{size}" if exact else f"at least {size}"
        raise TextPolicyError(
            STATUS_INPUT_TOO_LARGE,
            f"input not read: {shown} bytes, longer than the {cap}-byte input cap",
            resource="input",
            limit=cap,
            actual=size,
            actual_exact=exact,
            unit="bytes",
        )
    raw = _encode_utf16(data) if isinstance(data, str) else data
    if enc == Encoding.UTF16_NATIVE and len(raw) % 2 != 0:
        raise TextPolicyError(
            STATUS_INVALID_ARGUMENT,
            '"utf-16" bytes must have an even length',
        )
    return enc == Encoding.UTF16_NATIVE, enc, raw


__all__ = [
    "ABI_VERSION_MAJOR",
    "ABI_VERSION_MINOR",
    "CLEANING_COMPLETE",
    "CLEANING_INVALID",
    "CLEANING_INVALID_ENCODING",
    "ENCODING_UTF16_BE",
    "ENCODING_UTF16_LE",
    "ENCODING_UTF16_NATIVE",
    "ENCODING_UTF8",
    "EXPERIMENTAL_ABI_VERSION",
    "INSPECTION_COMPLETE",
    "INSPECTION_FORMAT",
    "INSPECTION_INVALID",
    "INSPECTION_INVALID_ENCODING",
    "OUTCOME_INVALID",
    "OUTCOME_PASS",
    "OUTCOME_REFUSE",
    "REVIEW_ATTENTION",
    "REVIEW_CLEAR",
    "REVIEW_INVALID",
    "REVIEW_INVALID_ENCODING",
    "STATUS_ALLOCATION_FAILED",
    "STATUS_BUFFER_TOO_SMALL",
    "STATUS_INPUT_TOO_LARGE",
    "STATUS_INTERNAL_ERROR",
    "STATUS_INVALID_ARGUMENT",
    "STATUS_OK",
    "STATUS_OUTPUT_CAPACITY",
    "STATUS_POLICY_ERROR",
    "STATUS_STORAGE_CAPACITY",
    "STATUS_UNSUPPORTED",
    "Accepted",
    "Bounds",
    "Catalogue",
    "CatalogueCheck",
    "CatalogueEdition",
    "CataloguePack",
    "CataloguePreset",
    "CatalogueReason",
    "CatalogueReviewReason",
    "CatalogueRule",
    "CatalogueUnit",
    "Change",
    "Character",
    "CheckStage",
    "CheckMessage",
    "Checked",
    "Cleaned",
    "CleaningOutcome",
    "Counts",
    "CoveringLocation",
    "Diagnostic",
    "DisjointLocation",
    "EditedCharacter",
    "Encoding",
    "EncodingSubject",
    "ExactLocation",
    "Feature",
    "FieldRefused",
    "FieldViolation",
    "Finding",
    "FindingReason",
    "Findings",
    "Ingress",
    "Inspection",
    "InspectionOutcome",
    "InvalidEncoding",
    "InvalidEncodingReason",
    "InvalidReview",
    "KeptCharacters",
    "KeptList",
    "KeptOccurrences",
    "KeptReviewLetters",
    "KeptReviewLocations",
    "KeptReviewScalars",
    "KeptScalars",
    "LimitReason",
    "LimitSubject",
    "Location",
    "MalformedInput",
    "Match",
    "Occurrence",
    "Options",
    "Outcome",
    "Policy",
    "PolicyErrorKind",
    "PolicySettings",
    "Reason",
    "Refused",
    "Repair",
    "RepairConflictReason",
    "RepairStage",
    "RepertoireReason",
    "RepertoireSubject",
    "Review",
    "ReviewClass",
    "ReviewCodePageReadings",
    "ReviewLetter",
    "ReviewLocation",
    "ReviewOutcome",
    "ReviewPossibleBytes",
    "ReviewReason",
    "ReviewRule",
    "ReviewScalar",
    "ReviewTags",
    "ReviewWord",
    "RuleReason",
    "RuleSubject",
    "ScalarFact",
    "Script",
    "ScriptSet",
    "Source",
    "Stage",
    "Status",
    "Subject",
    "SubjectCount",
    "TextPolicy",
    "TextPolicyError",
    "TransformEdit",
    "TransformHistory",
    "TransformStep",
    "Transformed",
    "Unit",
    "Violation",
    "WholeFieldLocation",
    "catalogue",
    "editions",
    "explain",
    "format_violation",
    "inspect",
    "review",
    "scalar_labels",
    "transform",
    "utf16_range",
]
