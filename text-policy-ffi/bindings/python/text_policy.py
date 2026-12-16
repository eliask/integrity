"""Zero-dependency Python ctypes bindings for the text-policy C11 ABI (version 1)."""

from __future__ import annotations

import ctypes
import json
import os
import sys
from collections.abc import Callable, Iterable, Mapping
from enum import IntEnum
from pathlib import Path
from typing import Any

ABI_VERSION = 1


class Status(IntEnum):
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


class Outcome(IntEnum):
    INVALID = 0
    PASS = 1
    REFUSE = 2


class Encoding(IntEnum):
    UTF8 = 1
    UTF16_NATIVE = 2
    UTF16_LE = 3
    UTF16_BE = 4


class RefusalClass(IntEnum):
    NONE = 0
    INVALID_ENCODING = 1
    RULE = 2
    STILL_MATCHES = 3
    REPAIR_CONFLICT = 4
    MAX_LIMIT = 5
    MIN_LIMIT = 6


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

ENCODING_UTF8 = int(Encoding.UTF8)
ENCODING_UTF16_NATIVE = int(Encoding.UTF16_NATIVE)
ENCODING_UTF16_LE = int(Encoding.UTF16_LE)
ENCODING_UTF16_BE = int(Encoding.UTF16_BE)

REFUSAL_NONE = int(RefusalClass.NONE)
REFUSAL_INVALID_ENCODING = int(RefusalClass.INVALID_ENCODING)
REFUSAL_RULE = int(RefusalClass.RULE)
REFUSAL_STILL_MATCHES = int(RefusalClass.STILL_MATCHES)
REFUSAL_REPAIR_CONFLICT = int(RefusalClass.REPAIR_CONFLICT)
REFUSAL_MAX_LIMIT = int(RefusalClass.MAX_LIMIT)
REFUSAL_MIN_LIMIT = int(RefusalClass.MIN_LIMIT)

_U64_MAX = (1 << 64) - 1

# Builder constants of the C ABI, by the names the policy string uses.
_ACTIONS = {"permit": 1, "reject": 2, "repair": 3}
_UNITS = {"bytes": 1, "scalars": 2, "utf16": 3, "graphemes": 4}
_BOMS = {"text": 1, "strip": 2}


class TextPolicyError(Exception):
    """Error raised when a text-policy ABI call fails or a handle is misused."""

    def __init__(self, status: int, message: str) -> None:
        self.status = Status(status) if status in Status._value2member_map_ else status
        super().__init__(message)


class _TpPolicy(ctypes.Structure):
    pass


class _TpPolicyBuilder(ctypes.Structure):
    pass


class _TpEvaluation(ctypes.Structure):
    pass


_TpPolicyPtr = ctypes.POINTER(_TpPolicy)
_TpPolicyBuilderPtr = ctypes.POINTER(_TpPolicyBuilder)
_TpEvaluationPtr = ctypes.POINTER(_TpEvaluation)


class tp_options_t(ctypes.Structure):
    """C ABI `tp_options_t` (24 bytes): caps in bytes for one call's input, output and storage.

    The input cap counts the bytes passed, 2 per UTF-16 code unit. Zero caps refuse every
    non-empty input.
    """

    _fields_ = [
        ("input_bytes", ctypes.c_uint64),
        ("output_bytes", ctypes.c_uint64),
        ("storage_bytes", ctypes.c_uint64),
    ]

    @classmethod
    def for_max_input(
        cls,
        max_input_bytes: int,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> tp_options_t:
        """The default caps for inputs up to `max_input_bytes`, which every such input fits.

        Size it from what the application accepts, never from an untrusted input's own length.
        """
        _check_u64(max_input_bytes, "max_input_bytes")
        lib = _get_library(lib_path)
        out = cls()
        status = lib.tp_options_for_max_input(ctypes.c_uint64(max_input_bytes), ctypes.byref(out))
        _check_status(status, "tp_options_for_max_input")
        return out


class tp_report_options_t(ctypes.Structure):
    """C ABI `tp_report_options_t` (12 bytes)."""

    _fields_ = [
        ("counts", ctypes.c_uint8),
        ("refused_candidate", ctypes.c_uint8),
        ("edit_map", ctypes.c_uint8),
        ("_reserved", ctypes.c_uint8),
        ("findings", ctypes.c_uint32),
        ("observations", ctypes.c_uint32),
    ]

    @classmethod
    def default(
        cls,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> tp_report_options_t:
        """Populate the documented default report options."""
        lib = _get_library(lib_path)
        out = cls()
        status = lib.tp_report_options_default(ctypes.byref(out))
        _check_status(status, "tp_report_options_default")
        return out


Options = tp_options_t
ReportOptions = tp_report_options_t


def _check_u64(value: int, name: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool):
        raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"{name} must be an integer")
    if value < 0 or value > _U64_MAX:
        raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"{name} out of u64 range")
    return value


def _check_status(status: int, context: str, detail: str | None = None) -> None:
    if status == STATUS_OK:
        return
    try:
        status_name = Status(status).name
    except ValueError:
        status_name = f"UNKNOWN({status})"
    msg = f"{context} failed with {status_name}"
    if detail:
        msg = f"{msg}: {detail}"
    raise TextPolicyError(status, msg)


def _platform_lib_names() -> tuple[str, ...]:
    if sys.platform == "darwin":
        return ("libtext_policy_ffi.dylib",)
    if os.name == "nt" or sys.platform == "win32":
        return ("text_policy_ffi.dll", "libtext_policy_ffi.dll")
    return ("libtext_policy_ffi.so",)


def _discover_library_path() -> Path:
    env_path = os.environ.get("TEXT_POLICY_LIB")
    if env_path:
        candidate = Path(env_path)
        if not candidate.is_file():
            raise TextPolicyError(
                STATUS_INVALID_ARGUMENT,
                f"TEXT_POLICY_LIB points to missing file: {candidate}",
            )
        return candidate.resolve()

    repo_root = Path(__file__).resolve().parents[3]
    names = _platform_lib_names()
    search_roots: list[Path] = []
    cargo_target = os.environ.get("CARGO_TARGET_DIR")
    if cargo_target:
        search_roots.append(Path(cargo_target))
    search_roots.append(repo_root / "target")

    candidates: list[Path] = []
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
    u8_ptr = ctypes.POINTER(ctypes.c_uint8)
    u16_ptr = ctypes.POINTER(ctypes.c_uint16)
    size_ptr = ctypes.POINTER(ctypes.c_size_t)
    options_ptr = ctypes.POINTER(tp_options_t)
    report_ptr = ctypes.POINTER(tp_report_options_t)

    cdll.tp_abi_version.argtypes = []
    cdll.tp_abi_version.restype = ctypes.c_uint32

    cdll.tp_editions_json.argtypes = [u8_ptr, ctypes.c_size_t, size_ptr]
    cdll.tp_editions_json.restype = ctypes.c_uint32

    cdll.tp_options_for_max_input.argtypes = [ctypes.c_uint64, options_ptr]
    cdll.tp_options_for_max_input.restype = ctypes.c_uint32

    cdll.tp_report_options_default.argtypes = [report_ptr]
    cdll.tp_report_options_default.restype = ctypes.c_uint32

    cdll.tp_policy_parse.argtypes = [
        u8_ptr,
        ctypes.c_size_t,
        ctypes.POINTER(_TpPolicyPtr),
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_policy_parse.restype = ctypes.c_uint32

    cdll.tp_policy_free.argtypes = [_TpPolicyPtr]
    cdll.tp_policy_free.restype = None

    cdll.tp_policy_builder_new.argtypes = [u8_ptr, ctypes.c_size_t, ctypes.POINTER(_TpPolicyBuilderPtr)]
    cdll.tp_policy_builder_new.restype = ctypes.c_uint32
    for name in ("tp_policy_builder_preset", "tp_policy_builder_repertoire_pack"):
        getattr(cdll, name).argtypes = [_TpPolicyBuilderPtr, u8_ptr, ctypes.c_size_t]
        getattr(cdll, name).restype = ctypes.c_uint32
    cdll.tp_policy_builder_action.argtypes = [_TpPolicyBuilderPtr, u8_ptr, ctypes.c_size_t, ctypes.c_uint32]
    cdll.tp_policy_builder_action.restype = ctypes.c_uint32
    cdll.tp_policy_builder_repertoire_any.argtypes = [_TpPolicyBuilderPtr]
    cdll.tp_policy_builder_repertoire_any.restype = ctypes.c_uint32
    cdll.tp_policy_builder_limit.argtypes = [
        _TpPolicyBuilderPtr,
        ctypes.c_uint32,
        ctypes.c_uint8,
        ctypes.c_uint64,
        ctypes.c_uint8,
        ctypes.c_uint64,
    ]
    cdll.tp_policy_builder_limit.restype = ctypes.c_uint32
    cdll.tp_policy_builder_bom.argtypes = [_TpPolicyBuilderPtr, ctypes.c_uint32]
    cdll.tp_policy_builder_bom.restype = ctypes.c_uint32
    cdll.tp_policy_builder_build.argtypes = [
        _TpPolicyBuilderPtr,
        ctypes.POINTER(_TpPolicyPtr),
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_policy_builder_build.restype = ctypes.c_uint32
    cdll.tp_policy_builder_free.argtypes = [_TpPolicyBuilderPtr]
    cdll.tp_policy_builder_free.restype = None

    cdll.tp_policy_string.argtypes = [
        _TpPolicyPtr,
        ctypes.POINTER(u8_ptr),
        size_ptr,
    ]
    cdll.tp_policy_string.restype = ctypes.c_uint32

    cdll.tp_evaluate_bytes.argtypes = [
        _TpPolicyPtr,
        ctypes.c_uint32,
        u8_ptr,
        ctypes.c_size_t,
        options_ptr,
        report_ptr,
        ctypes.POINTER(_TpEvaluationPtr),
    ]
    cdll.tp_evaluate_bytes.restype = ctypes.c_uint32

    cdll.tp_evaluate_utf16.argtypes = [
        _TpPolicyPtr,
        u16_ptr,
        ctypes.c_size_t,
        options_ptr,
        report_ptr,
        ctypes.POINTER(_TpEvaluationPtr),
    ]
    cdll.tp_evaluate_utf16.restype = ctypes.c_uint32

    cdll.tp_scripts_bytes.argtypes = [
        u8_ptr,
        ctypes.c_size_t,
        ctypes.c_uint32,
        u8_ptr,
        ctypes.c_size_t,
        options_ptr,
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_scripts_bytes.restype = ctypes.c_uint32

    cdll.tp_scripts_utf16.argtypes = [
        u8_ptr,
        ctypes.c_size_t,
        u16_ptr,
        ctypes.c_size_t,
        options_ptr,
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_scripts_utf16.restype = ctypes.c_uint32

    cdll.tp_evaluation_free.argtypes = [_TpEvaluationPtr]
    cdll.tp_evaluation_free.restype = None

    cdll.tp_evaluation_outcome.argtypes = [_TpEvaluationPtr]
    cdll.tp_evaluation_outcome.restype = ctypes.c_uint32

    cdll.tp_evaluation_accepted_utf8.argtypes = [
        _TpEvaluationPtr,
        ctypes.POINTER(u8_ptr),
        size_ptr,
    ]
    cdll.tp_evaluation_accepted_utf8.restype = ctypes.c_uint32

    cdll.tp_evaluation_refusal_class.argtypes = [_TpEvaluationPtr]
    cdll.tp_evaluation_refusal_class.restype = ctypes.c_uint32

    cdll.tp_evaluation_refusal_json.argtypes = [
        _TpEvaluationPtr,
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_evaluation_refusal_json.restype = ctypes.c_uint32

    cdll.tp_evaluation_ledger_json.argtypes = [
        _TpEvaluationPtr,
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_evaluation_ledger_json.restype = ctypes.c_uint32

    cdll.tp_evaluation_report_json.argtypes = [
        _TpEvaluationPtr,
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_evaluation_report_json.restype = ctypes.c_uint32

    version = cdll.tp_abi_version()
    if version != ABI_VERSION:
        raise TextPolicyError(
            STATUS_UNSUPPORTED,
            f"ABI version mismatch: expected {ABI_VERSION}, got {version}",
        )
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


def _read_borrowed_bytes(call: Any, context: str) -> bytes:
    ptr = ctypes.POINTER(ctypes.c_uint8)()
    length = ctypes.c_size_t(0)
    status = call(ctypes.byref(ptr), ctypes.byref(length))
    _check_status(status, context)
    if length.value == 0:
        return b""
    return ctypes.string_at(ptr, length.value)


def _normalize_encoding(encoding: str | int | None) -> Encoding:
    if encoding is None:
        return Encoding.UTF8
    if isinstance(encoding, int) and not isinstance(encoding, bool):
        try:
            return Encoding(encoding)
        except ValueError as exc:
            raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"unknown encoding {encoding!r}") from exc
    if isinstance(encoding, str):
        mapping = {
            "utf-8": Encoding.UTF8,
            "utf8": Encoding.UTF8,
            "utf-16-native": Encoding.UTF16_NATIVE,
            "utf-16-le": Encoding.UTF16_LE,
            "utf-16le": Encoding.UTF16_LE,
            "utf-16-be": Encoding.UTF16_BE,
            "utf-16be": Encoding.UTF16_BE,
        }
        norm = mapping.get(encoding.lower())
        if norm is not None:
            return norm
    raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"unknown encoding {encoding!r}")


def editions(lib_path: str | os.PathLike[str] | None = None) -> list[dict[str, str]]:
    """Return the editions this library installs, oldest first, as `{id, digest}` dicts."""
    lib = _get_library(lib_path)
    raw = _read_sized_bytes(lib.tp_editions_json, "tp_editions_json")
    return json.loads(raw.decode("utf-8"))


def _bytes_arg(data: bytes) -> tuple[Any, int]:
    """A ctypes buffer and length for `data`; `NULL` for no bytes."""
    return ((ctypes.c_uint8 * len(data)).from_buffer_copy(data) if data else None), len(data)


def _id_arg(value: object, kind: str) -> tuple[Any, int]:
    if not isinstance(value, str):
        raise TypeError(f"{kind} must be str, got {type(value).__name__}")
    return _bytes_arg(value.encode("utf-8", "surrogatepass"))


def _choice(table: dict[str, int], value: object, kind: str) -> int:
    if not isinstance(value, str) or value not in table:
        names = ", ".join(repr(name) for name in table)
        raise TextPolicyError(STATUS_INVALID_ARGUMENT, f"{kind} must be one of {names}, got {value!r}")
    return table[value]


def _check_builder(status: int, context: str, what: str) -> None:
    if status == STATUS_UNSUPPORTED:
        raise TextPolicyError(status, f"this library does not know {what}")
    _check_status(status, context, what)


def _make_policy(call: Callable[[Any, Any, int, Any], int], context: str) -> _TpPolicyPtr:
    """Run a call that makes a policy, raising its full diagnostic on a policy error."""
    err_cap = 4096
    err_buf = (ctypes.c_uint8 * err_cap)()
    err_len = ctypes.c_size_t(0)
    out_policy = _TpPolicyPtr()
    status = call(ctypes.byref(out_policy), err_buf, err_cap, ctypes.byref(err_len))
    if status == STATUS_POLICY_ERROR and err_len.value > err_cap:
        err_cap = err_len.value
        err_buf = (ctypes.c_uint8 * err_cap)()
        status = call(ctypes.byref(out_policy), err_buf, err_cap, ctypes.byref(err_len))
    if status == STATUS_POLICY_ERROR:
        shown = min(err_len.value, err_cap)
        detail = ctypes.string_at(err_buf, shown).decode("utf-8", errors="replace") if shown > 0 else ""
        raise TextPolicyError(status, detail)
    _check_status(status, context)
    if not out_policy:
        raise TextPolicyError(STATUS_INTERNAL_ERROR, f"{context} returned NULL policy")
    return out_policy


class Evaluation:
    """Single-owner evaluation handle returned by `Policy.evaluate`."""

    def __init__(self, lib: ctypes.CDLL, ptr: _TpEvaluationPtr) -> None:
        self._lib = lib
        self._free_fn = lib.tp_evaluation_free
        self._ptr: _TpEvaluationPtr | None = ptr

    def _require_ptr(self) -> _TpEvaluationPtr:
        if not self._ptr:
            raise TextPolicyError(STATUS_INVALID_ARGUMENT, "Evaluation handle is closed")
        return self._ptr

    def close(self) -> None:
        ptr = getattr(self, "_ptr", None)
        if ptr:
            self._ptr = None
            free_fn = getattr(self, "_free_fn", None)
            if free_fn is not None:
                free_fn(ptr)

    def __enter__(self) -> Evaluation:
        self._require_ptr()
        return self

    def __exit__(self, *args: object) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()

    @property
    def outcome(self) -> Outcome:
        ptr = self._require_ptr()
        return Outcome(self._lib.tp_evaluation_outcome(ptr))

    @property
    def accepted_bytes(self) -> bytes:
        ptr = self._require_ptr()
        return _read_borrowed_bytes(
            lambda out_p, out_l: self._lib.tp_evaluation_accepted_utf8(ptr, out_p, out_l),
            "tp_evaluation_accepted_utf8",
        )

    @property
    def accepted(self) -> str:
        return self.accepted_bytes.decode("utf-8")

    @property
    def refusal_class(self) -> RefusalClass:
        ptr = self._require_ptr()
        return RefusalClass(self._lib.tp_evaluation_refusal_class(ptr))

    @property
    def refusal(self) -> dict[str, Any] | None:
        ptr = self._require_ptr()
        if self.outcome != Outcome.REFUSE:
            return None
        raw = _read_sized_bytes(
            lambda buf, cap, out_l: self._lib.tp_evaluation_refusal_json(ptr, buf, cap, out_l),
            "tp_evaluation_refusal_json",
        )
        return json.loads(raw.decode("utf-8"))

    @property
    def ledger(self) -> list[dict[str, Any]]:
        ptr = self._require_ptr()
        raw = _read_sized_bytes(
            lambda buf, cap, out_l: self._lib.tp_evaluation_ledger_json(ptr, buf, cap, out_l),
            "tp_evaluation_ledger_json",
        )
        return json.loads(raw.decode("utf-8"))

    @property
    def report(self) -> dict[str, Any]:
        ptr = self._require_ptr()
        raw = _read_sized_bytes(
            lambda buf, cap, out_l: self._lib.tp_evaluation_report_json(ptr, buf, cap, out_l),
            "tp_evaluation_report_json",
            initial_cap=1024,
        )
        return json.loads(raw.decode("utf-8"))


class Policy:
    """Immutable policy handle. Its pinned `tp1:` string, `policy_string`, is the whole policy."""

    def __init__(self, lib: ctypes.CDLL, ptr: _TpPolicyPtr) -> None:
        self._lib = lib
        self._free_fn = lib.tp_policy_free
        self._ptr: _TpPolicyPtr | None = ptr

    @classmethod
    def parse(
        cls,
        pinned: str,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> Policy:
        """Parse a pinned `tp1:` string, as `policy_string` gives it.

        Every other spelling is refused, including a short form such as `prose@1:any`;
        make a new policy with `Policy.build`.
        """
        if not isinstance(pinned, str):
            raise TypeError(f"policy string must be str, got {type(pinned).__name__}")
        lib = _get_library(lib_path)
        buf, length = _bytes_arg(pinned.encode("utf-8", "surrogatepass"))
        return cls(
            lib,
            _make_policy(
                lambda out, err_buf, err_cap, err_len: lib.tp_policy_parse(
                    buf, length, out, err_buf, err_cap, err_len
                ),
                "tp_policy_parse",
            ),
        )

    @classmethod
    def build(
        cls,
        *,
        edition: str,
        repertoire: str | Iterable[str],
        preset: str | None = None,
        actions: Mapping[str, str] | None = None,
        limits: Mapping[str, Mapping[str, int | None]] | None = None,
        bom: str = "text",
        lib_path: str | os.PathLike[str] | None = None,
    ) -> Policy:
        """Build a policy under the installed `edition`.

        `repertoire` is `"any"` or pack IDs such as `["latin@1"]`. `preset`, such as `"prose@1"`,
        gives the starting rules; `actions` then sets each named rule to `"reject"`, `"repair"`
        or `"permit"`, which removes it. `limits` maps a unit (`"bytes"`, `"scalars"`, `"utf16"`
        or `"graphemes"`) to inclusive bounds such as `{"max": 80}`. `bom` is `"text"` or
        `"strip"`, which removes an exact initial signature of the declared encoding.
        """
        lib = _get_library(lib_path)
        builder = _TpPolicyBuilderPtr()
        _check_builder(
            lib.tp_policy_builder_new(*_id_arg(edition, "edition"), ctypes.byref(builder)),
            "tp_policy_builder_new",
            f"edition {edition!r}",
        )
        try:
            if preset is not None:
                _check_builder(
                    lib.tp_policy_builder_preset(builder, *_id_arg(preset, "preset")),
                    "tp_policy_builder_preset",
                    f"preset {preset!r}",
                )
            for rule, action in (actions or {}).items():
                _check_builder(
                    lib.tp_policy_builder_action(
                        builder, *_id_arg(rule, "rule"), _choice(_ACTIONS, action, "action")
                    ),
                    "tp_policy_builder_action",
                    f"rule {rule!r}",
                )
            if repertoire == "any":
                _check_status(lib.tp_policy_builder_repertoire_any(builder), "tp_policy_builder_repertoire_any")
            elif isinstance(repertoire, str):
                raise TextPolicyError(
                    STATUS_INVALID_ARGUMENT,
                    f'repertoire must be "any" or a list of pack IDs, got {repertoire!r}',
                )
            else:
                for pack in repertoire:
                    _check_builder(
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
                _check_status(
                    lib.tp_policy_builder_limit(
                        builder,
                        _choice(_UNITS, unit, "unit"),
                        int(low is not None),
                        0 if low is None else _check_u64(low, f"{unit} min"),
                        int(high is not None),
                        0 if high is None else _check_u64(high, f"{unit} max"),
                    ),
                    "tp_policy_builder_limit",
                )
            _check_status(
                lib.tp_policy_builder_bom(builder, _choice(_BOMS, bom, "bom")), "tp_policy_builder_bom"
            )
            return cls(
                lib,
                _make_policy(
                    lambda out, err_buf, err_cap, err_len: lib.tp_policy_builder_build(
                        builder, out, err_buf, err_cap, err_len
                    ),
                    "tp_policy_builder_build",
                ),
            )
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
        ptr = self._require_ptr()
        return _read_borrowed_bytes(
            lambda out_p, out_l: self._lib.tp_policy_string(ptr, out_p, out_l),
            "tp_policy_string",
        ).decode("ascii")

    def evaluate(
        self,
        input_data: str | bytes | bytearray | memoryview,
        options: tp_options_t,
        report: tp_report_options_t | None = None,
        *,
        encoding: str | int | None = None,
    ) -> Evaluation:
        """Evaluate text (`str` via native UTF-16 code units) or encoded bytes under this policy.

        A call that needs more than a cap in `options` raises `TextPolicyError` with
        `STATUS_INPUT_TOO_LARGE` (checked before the input is copied), `STATUS_OUTPUT_CAPACITY`
        or `STATUS_STORAGE_CAPACITY`, and gives no result.
        """
        ptr = self._require_ptr()
        _check_options(options)
        if report is not None and not isinstance(report, tp_report_options_t):
            raise TypeError(f"report must be tp_report_options_t or None, got {type(report).__name__}")
        report_ref = ctypes.byref(report) if report is not None else None
        out_eval = _TpEvaluationPtr()

        units, enc, buf, length = _input_buffer(input_data, encoding, options.input_bytes)
        if units:
            status = self._lib.tp_evaluate_utf16(
                ptr, buf, length, ctypes.byref(options), report_ref, ctypes.byref(out_eval)
            )
            _check_status(status, "tp_evaluate_utf16")
        else:
            status = self._lib.tp_evaluate_bytes(
                ptr, int(enc), buf, length, ctypes.byref(options), report_ref, ctypes.byref(out_eval)
            )
            _check_status(status, "tp_evaluate_bytes")

        if not out_eval:
            raise TextPolicyError(STATUS_INTERNAL_ERROR, "evaluation handle was NULL")
        return Evaluation(self._lib, out_eval)


def _check_options(options: Any) -> None:
    if not isinstance(options, tp_options_t):
        raise TypeError(f"options must be tp_options_t, got {type(options).__name__}")


def _input_size(input_data: str | memoryview) -> int:
    """The bytes the call passes for `input_data`, counted without copying it.

    A `str` passes as UTF-16: 2 bytes per code unit, and a scalar above U+FFFF takes two units.
    """
    if isinstance(input_data, memoryview):
        return input_data.nbytes
    scalars = len(input_data)
    if input_data.isascii() or max(input_data, default="\0") <= "\uffff":
        return 2 * scalars
    return 2 * (scalars + sum(1 for ch in input_data if ch > "\uffff"))


def _encode_utf16(text: str) -> bytes:
    """`text` as native UTF-16 code units, lone surrogates included."""
    return text.encode("utf-16-le" if sys.byteorder == "little" else "utf-16-be", "surrogatepass")


def _copy_input(raw: bytes | memoryview, units: bool) -> Any:
    """A ctypes copy of `raw`, as code units when `units`; `NULL` for no bytes."""
    if units:
        return (ctypes.c_uint16 * (len(raw) // 2)).from_buffer_copy(raw) if raw else None
    return (ctypes.c_uint8 * len(raw)).from_buffer_copy(raw) if raw else None


def _input_buffer(
    input_data: str | bytes | bytearray | memoryview, encoding: str | int | None, input_cap: int
) -> tuple[bool, Encoding, Any, int]:
    """`(units, encoding, buffer, length)`: native UTF-16 code units when `units`, else encoded bytes.

    A `str` passes as native UTF-16 code units (`surrogatepass`), so lone surrogates reach the engine.
    An input longer than `input_cap` bytes raises `STATUS_INPUT_TOO_LARGE` before it is encoded or
    copied.
    """
    data: str | memoryview
    if isinstance(input_data, str):
        if encoding is not None and _normalize_encoding(encoding) != Encoding.UTF16_NATIVE:
            raise TextPolicyError(
                STATUS_INVALID_ARGUMENT,
                "str inputs use native UTF-16 code units; encode to bytes for explicit byte encodings",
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
    if _input_size(data) > input_cap:
        raise TextPolicyError(
            STATUS_INPUT_TOO_LARGE,
            f"input not evaluated: longer than the {input_cap}-byte input cap",
        )
    raw = _encode_utf16(data) if isinstance(data, str) else data
    if enc == Encoding.UTF16_NATIVE:
        if len(raw) % 2 != 0:
            raise TextPolicyError(
                STATUS_INVALID_ARGUMENT,
                "utf-16-native byte input must have an even byte length",
            )
        return True, enc, _copy_input(raw, True), len(raw) // 2
    return False, enc, _copy_input(raw, False), len(raw)


def scripts(
    edition: str,
    input_data: str | bytes | bytearray | memoryview,
    options: tp_options_t,
    *,
    encoding: str | int | None = None,
    lib_path: str | os.PathLike[str] | None = None,
) -> dict[str, Any]:
    """Count the scripts a text uses, from the Script_Extensions data of installed `edition`.

    Returns the `tp_scripts_*` JSON as a dict: `outcome` (`complete` or `invalid-encoding`),
    `counts` (most scalars first, each with `scalars` and the `scripts` of one Script_Extensions
    value), `edition` and `encoding`. A character several scripts share counts once, under all
    of them. An edition the library does not install raises `TextPolicyError` with
    `STATUS_UNSUPPORTED`; the caps in `options` raise as in `Policy.evaluate`.
    """
    lib = _get_library(lib_path)
    _check_options(options)
    units, enc, buf, length = _input_buffer(input_data, encoding, options.input_bytes)
    edition_buf, edition_len = _bytes_arg(edition.encode("utf-8"))
    if units:
        raw = _read_sized_bytes(
            lambda out, cap, out_l: lib.tp_scripts_utf16(
                edition_buf, edition_len, buf, length, ctypes.byref(options), out, cap, out_l
            ),
            "tp_scripts_utf16",
            1024,
        )
    else:
        raw = _read_sized_bytes(
            lambda out, cap, out_l: lib.tp_scripts_bytes(
                edition_buf, edition_len, int(enc), buf, length, ctypes.byref(options), out, cap, out_l
            ),
            "tp_scripts_bytes",
            1024,
        )
    return json.loads(raw.decode("utf-8"))


def iter_u16_units(units: list[int] | tuple[int, ...]) -> bytes:
    """Pack integer UTF-16 code units into native-endian bytes for `utf-16-native` testing."""
    arr = (ctypes.c_uint16 * len(units))(*units)
    return bytes(arr)


__all__ = [
    "ABI_VERSION",
    "ENCODING_UTF16_BE",
    "ENCODING_UTF16_LE",
    "ENCODING_UTF16_NATIVE",
    "ENCODING_UTF8",
    "Encoding",
    "Evaluation",
    "OUTCOME_INVALID",
    "OUTCOME_PASS",
    "OUTCOME_REFUSE",
    "Options",
    "Outcome",
    "Policy",
    "REFUSAL_INVALID_ENCODING",
    "REFUSAL_MAX_LIMIT",
    "REFUSAL_MIN_LIMIT",
    "REFUSAL_NONE",
    "REFUSAL_REPAIR_CONFLICT",
    "REFUSAL_RULE",
    "REFUSAL_STILL_MATCHES",
    "RefusalClass",
    "ReportOptions",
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
    "Status",
    "TextPolicyError",
    "editions",
    "scripts",
    "tp_options_t",
    "tp_report_options_t",
]
