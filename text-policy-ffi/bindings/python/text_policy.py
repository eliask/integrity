"""Zero-dependency Python ctypes bindings for the text-policy C11 ABI (version 1)."""

from __future__ import annotations

import ctypes
import json
import os
import sys
from dataclasses import dataclass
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


class Outcome(IntEnum):
    INVALID = 0
    PASS = 1
    REFUSE = 2
    INCOMPLETE = 3


class Encoding(IntEnum):
    UTF8 = 1
    UTF16_NATIVE = 2
    UTF16_LE = 3
    UTF16_BE = 4


class Exhaustion(IntEnum):
    NONE = 0
    INPUT_BYTES = 1
    OUTPUT_BYTES = 2
    WORK = 3
    WORKING_STORAGE = 4
    CANCELLED = 5
    ALLOCATION_FAILED = 6
    INTERNAL = 7


class RefusalClass(IntEnum):
    NONE = 0
    INVALID_ENCODING = 1
    RULE = 2
    STILL_MATCHES = 3
    REPAIR_CONFLICT = 4
    MAX_LIMIT = 5
    MIN_LIMIT = 6


class ProjectionKind(IntEnum):
    INVALID = 0
    EXACT = 1
    AMBIGUOUS = 2
    DELETED_LEFT = 3
    DELETED_RIGHT = 4
    UNAVAILABLE = 5


class Affinity(IntEnum):
    NONE = 0
    LEFT = 1
    RIGHT = 2


STATUS_OK = int(Status.OK)
STATUS_INVALID_ARGUMENT = int(Status.INVALID_ARGUMENT)
STATUS_POLICY_ERROR = int(Status.POLICY_ERROR)
STATUS_ALLOCATION_FAILED = int(Status.ALLOCATION_FAILED)
STATUS_BUFFER_TOO_SMALL = int(Status.BUFFER_TOO_SMALL)
STATUS_UNSUPPORTED = int(Status.UNSUPPORTED)
STATUS_INTERNAL_ERROR = int(Status.INTERNAL_ERROR)

OUTCOME_INVALID = int(Outcome.INVALID)
OUTCOME_PASS = int(Outcome.PASS)
OUTCOME_REFUSE = int(Outcome.REFUSE)
OUTCOME_INCOMPLETE = int(Outcome.INCOMPLETE)

ENCODING_UTF8 = int(Encoding.UTF8)
ENCODING_UTF16_NATIVE = int(Encoding.UTF16_NATIVE)
ENCODING_UTF16_LE = int(Encoding.UTF16_LE)
ENCODING_UTF16_BE = int(Encoding.UTF16_BE)

EXHAUSTION_NONE = int(Exhaustion.NONE)
EXHAUSTION_INPUT_BYTES = int(Exhaustion.INPUT_BYTES)
EXHAUSTION_OUTPUT_BYTES = int(Exhaustion.OUTPUT_BYTES)
EXHAUSTION_WORK = int(Exhaustion.WORK)
EXHAUSTION_WORKING_STORAGE = int(Exhaustion.WORKING_STORAGE)
EXHAUSTION_CANCELLED = int(Exhaustion.CANCELLED)
EXHAUSTION_ALLOCATION_FAILED = int(Exhaustion.ALLOCATION_FAILED)
EXHAUSTION_INTERNAL = int(Exhaustion.INTERNAL)

REFUSAL_NONE = int(RefusalClass.NONE)
REFUSAL_INVALID_ENCODING = int(RefusalClass.INVALID_ENCODING)
REFUSAL_RULE = int(RefusalClass.RULE)
REFUSAL_STILL_MATCHES = int(RefusalClass.STILL_MATCHES)
REFUSAL_REPAIR_CONFLICT = int(RefusalClass.REPAIR_CONFLICT)
REFUSAL_MAX_LIMIT = int(RefusalClass.MAX_LIMIT)
REFUSAL_MIN_LIMIT = int(RefusalClass.MIN_LIMIT)

PROJECTION_INVALID = int(ProjectionKind.INVALID)
PROJECTION_EXACT = int(ProjectionKind.EXACT)
PROJECTION_AMBIGUOUS = int(ProjectionKind.AMBIGUOUS)
PROJECTION_DELETED_LEFT = int(ProjectionKind.DELETED_LEFT)
PROJECTION_DELETED_RIGHT = int(ProjectionKind.DELETED_RIGHT)
PROJECTION_UNAVAILABLE = int(ProjectionKind.UNAVAILABLE)

AFFINITY_NONE = int(Affinity.NONE)
AFFINITY_LEFT = int(Affinity.LEFT)
AFFINITY_RIGHT = int(Affinity.RIGHT)

_U64_MAX = (1 << 64) - 1

_PROJECTION_KIND_NAMES = {
    ProjectionKind.INVALID: "invalid",
    ProjectionKind.EXACT: "exact",
    ProjectionKind.AMBIGUOUS: "ambiguous",
    ProjectionKind.DELETED_LEFT: "deleted_left",
    ProjectionKind.DELETED_RIGHT: "deleted_right",
    ProjectionKind.UNAVAILABLE: "unavailable",
}

_AFFINITY_NAMES = {
    Affinity.NONE: "none",
    Affinity.LEFT: "left",
    Affinity.RIGHT: "right",
}


class TextPolicyError(Exception):
    """Error raised when a text-policy ABI call fails or a handle is misused."""

    def __init__(self, status: int, message: str) -> None:
        self.status = Status(status) if status in Status._value2member_map_ else status
        super().__init__(message)


class _TpPolicy(ctypes.Structure):
    pass


class _TpEvaluation(ctypes.Structure):
    pass


_TpPolicyPtr = ctypes.POINTER(_TpPolicy)
_TpEvaluationPtr = ctypes.POINTER(_TpEvaluation)


class tp_budget_t(ctypes.Structure):
    """C ABI `tp_budget_t` (56 bytes). Zero-initialized defaults fail closed."""

    _fields_ = [
        ("input_bytes", ctypes.c_uint64),
        ("output_bytes", ctypes.c_uint64),
        ("working_storage_bytes", ctypes.c_uint64),
        ("work", ctypes.c_uint64),
        ("has_optional_work", ctypes.c_uint8),
        ("has_optional_storage_bytes", ctypes.c_uint8),
        ("_reserved", ctypes.c_uint8 * 6),
        ("optional_work", ctypes.c_uint64),
        ("optional_storage_bytes", ctypes.c_uint64),
    ]

    @classmethod
    def for_max_input(
        cls,
        max_input_bytes: int,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> tp_budget_t:
        """Populate a default budget sized for the configured maximum input bytes."""
        if not isinstance(max_input_bytes, int) or isinstance(max_input_bytes, bool):
            raise TextPolicyError(STATUS_INVALID_ARGUMENT, "max_input_bytes must be an integer")
        if max_input_bytes < 0 or max_input_bytes > _U64_MAX:
            raise TextPolicyError(STATUS_INVALID_ARGUMENT, "max_input_bytes out of u64 range")
        lib = _get_library(lib_path)
        out = cls()
        status = lib.tp_budget_for_max_input(ctypes.c_uint64(max_input_bytes), ctypes.byref(out))
        _check_status(status, "tp_budget_for_max_input")
        return out

    def set_optional_work(self, value: int | None) -> None:
        if value is None:
            self.has_optional_work = 0
            self.optional_work = 0
        else:
            self.has_optional_work = 1
            self.optional_work = _check_u64(value, "optional_work")

    def set_optional_storage_bytes(self, value: int | None) -> None:
        if value is None:
            self.has_optional_storage_bytes = 0
            self.optional_storage_bytes = 0
        else:
            self.has_optional_storage_bytes = 1
            self.optional_storage_bytes = _check_u64(value, "optional_storage_bytes")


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


class tp_projected_span_t(ctypes.Structure):
    """C ABI `tp_projected_span_t` (40 bytes)."""

    _fields_ = [
        ("kind", ctypes.c_uint32),
        ("source_id", ctypes.c_uint32),
        ("start", ctypes.c_uint64),
        ("end", ctypes.c_uint64),
        ("offset", ctypes.c_uint64),
        ("affinity", ctypes.c_uint32),
        ("_reserved", ctypes.c_uint32),
    ]


Budget = tp_budget_t
ReportOptions = tp_report_options_t


@dataclass(frozen=True)
class ProjectedSpan:
    """Result of projecting a half-open original span forward to the accepted output."""

    kind: ProjectionKind
    source_id: int
    start: int
    end: int
    offset: int
    affinity: Affinity

    @property
    def kind_name(self) -> str:
        return _PROJECTION_KIND_NAMES.get(self.kind, "invalid")

    @property
    def affinity_name(self) -> str:
        return _AFFINITY_NAMES.get(self.affinity, "none")

    @property
    def span(self) -> tuple[int, int] | None:
        if self.kind in (ProjectionKind.EXACT, ProjectionKind.AMBIGUOUS):
            return (self.start, self.end)
        return None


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
    budget_ptr = ctypes.POINTER(tp_budget_t)
    opts_ptr = ctypes.POINTER(tp_report_options_t)
    proj_ptr = ctypes.POINTER(tp_projected_span_t)

    cdll.tp_abi_version.argtypes = []
    cdll.tp_abi_version.restype = ctypes.c_uint32

    cdll.tp_editions_json.argtypes = [u8_ptr, ctypes.c_size_t, size_ptr]
    cdll.tp_editions_json.restype = ctypes.c_uint32

    cdll.tp_budget_for_max_input.argtypes = [ctypes.c_uint64, budget_ptr]
    cdll.tp_budget_for_max_input.restype = ctypes.c_uint32

    cdll.tp_report_options_default.argtypes = [opts_ptr]
    cdll.tp_report_options_default.restype = ctypes.c_uint32

    cdll.tp_policy_compile.argtypes = [
        u8_ptr,
        ctypes.c_size_t,
        ctypes.POINTER(_TpPolicyPtr),
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_policy_compile.restype = ctypes.c_uint32

    cdll.tp_policy_compile_string.argtypes = cdll.tp_policy_compile.argtypes
    cdll.tp_policy_compile_string.restype = ctypes.c_uint32

    cdll.tp_policy_free.argtypes = [_TpPolicyPtr]
    cdll.tp_policy_free.restype = None

    cdll.tp_policy_canonical_json.argtypes = [
        _TpPolicyPtr,
        ctypes.POINTER(u8_ptr),
        size_ptr,
    ]
    cdll.tp_policy_canonical_json.restype = ctypes.c_uint32

    cdll.tp_policy_digest_hex.argtypes = [
        _TpPolicyPtr,
        ctypes.POINTER(u8_ptr),
        size_ptr,
    ]
    cdll.tp_policy_digest_hex.restype = ctypes.c_uint32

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
        budget_ptr,
        opts_ptr,
        ctypes.POINTER(_TpEvaluationPtr),
    ]
    cdll.tp_evaluate_bytes.restype = ctypes.c_uint32

    cdll.tp_evaluate_utf16.argtypes = [
        _TpPolicyPtr,
        u16_ptr,
        ctypes.c_size_t,
        budget_ptr,
        opts_ptr,
        ctypes.POINTER(_TpEvaluationPtr),
    ]
    cdll.tp_evaluate_utf16.restype = ctypes.c_uint32

    cdll.tp_scripts_bytes.argtypes = [
        ctypes.c_uint32,
        u8_ptr,
        ctypes.c_size_t,
        budget_ptr,
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_scripts_bytes.restype = ctypes.c_uint32

    cdll.tp_scripts_utf16.argtypes = [
        u16_ptr,
        ctypes.c_size_t,
        budget_ptr,
        u8_ptr,
        ctypes.c_size_t,
        size_ptr,
    ]
    cdll.tp_scripts_utf16.restype = ctypes.c_uint32

    cdll.tp_evaluation_free.argtypes = [_TpEvaluationPtr]
    cdll.tp_evaluation_free.restype = None

    cdll.tp_evaluation_outcome.argtypes = [_TpEvaluationPtr]
    cdll.tp_evaluation_outcome.restype = ctypes.c_uint32

    cdll.tp_evaluation_exhaustion.argtypes = [_TpEvaluationPtr]
    cdll.tp_evaluation_exhaustion.restype = ctypes.c_uint32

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

    cdll.tp_evaluation_project_span.argtypes = [
        _TpEvaluationPtr,
        ctypes.c_uint64,
        ctypes.c_uint64,
        ctypes.c_uint64,
        proj_ptr,
    ]
    cdll.tp_evaluation_project_span.restype = ctypes.c_uint32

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
    """Return compiled-in edition metadata as a list of `{id, digest}` dicts."""
    lib = _get_library(lib_path)
    raw = _read_sized_bytes(lib.tp_editions_json, "tp_editions_json")
    return json.loads(raw.decode("utf-8"))


def _compile(compile_fn: Any, data: bytes, context: str) -> _TpPolicyPtr:
    """Call a `tp_policy_compile*` function, raising the full diagnostic on a policy error."""
    data_len = len(data)
    data_buf = (ctypes.c_uint8 * data_len).from_buffer_copy(data) if data_len > 0 else None
    err_cap = 4096
    err_buf = (ctypes.c_uint8 * err_cap)()
    err_len = ctypes.c_size_t(0)
    out_policy = _TpPolicyPtr()

    def call() -> int:
        return compile_fn(
            data_buf,
            data_len,
            ctypes.byref(out_policy),
            err_buf,
            err_cap,
            ctypes.byref(err_len),
        )

    status = call()
    if status == STATUS_POLICY_ERROR and err_len.value > err_cap:
        err_cap = err_len.value
        err_buf = (ctypes.c_uint8 * err_cap)()
        status = call()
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
    def exhaustion(self) -> Exhaustion:
        ptr = self._require_ptr()
        return Exhaustion(self._lib.tp_evaluation_exhaustion(ptr))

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

    def project_span(self, start: int, end: int, work_budget: int = 1024) -> ProjectedSpan:
        ptr = self._require_ptr()
        u_start = _check_u64(start, "start")
        u_end = _check_u64(end, "end")
        u_work = _check_u64(work_budget, "work_budget")
        out = tp_projected_span_t()
        status = self._lib.tp_evaluation_project_span(
            ptr,
            ctypes.c_uint64(u_start),
            ctypes.c_uint64(u_end),
            ctypes.c_uint64(u_work),
            ctypes.byref(out),
        )
        _check_status(status, "tp_evaluation_project_span")
        return ProjectedSpan(
            kind=ProjectionKind(out.kind),
            source_id=out.source_id,
            start=out.start,
            end=out.end,
            offset=out.offset,
            affinity=Affinity(out.affinity),
        )


class Policy:
    """Immutable compiled schema-1 policy handle."""

    def __init__(self, lib: ctypes.CDLL, ptr: _TpPolicyPtr) -> None:
        self._lib = lib
        self._free_fn = lib.tp_policy_free
        self._ptr: _TpPolicyPtr | None = ptr

    @classmethod
    def compile(
        cls,
        doc: str | bytes | bytearray | memoryview | dict[str, Any],
        lib_path: str | os.PathLike[str] | None = None,
    ) -> Policy:
        """Parse and compile a compact or expanded schema-1 JSON policy document."""
        if isinstance(doc, dict):
            doc_bytes = json.dumps(doc, ensure_ascii=False).encode("utf-8")
        elif isinstance(doc, str):
            doc_bytes = doc.encode("utf-8")
        elif isinstance(doc, (bytes, bytearray, memoryview)):
            doc_bytes = bytes(doc)
        else:
            raise TypeError(f"policy doc must be str, bytes, or dict, got {type(doc).__name__}")
        lib = _get_library(lib_path)
        return cls(lib, _compile(lib.tp_policy_compile, doc_bytes, "tp_policy_compile"))

    @classmethod
    def compile_string(
        cls,
        policy_string: str,
        lib_path: str | os.PathLike[str] | None = None,
    ) -> Policy:
        """Resolve and compile a `tp1:` policy string or a short policy."""
        if not isinstance(policy_string, str):
            raise TypeError(f"policy string must be str, got {type(policy_string).__name__}")
        lib = _get_library(lib_path)
        raw = policy_string.encode("utf-8", "surrogatepass")
        return cls(lib, _compile(lib.tp_policy_compile_string, raw, "tp_policy_compile_string"))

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
    def canonical_json(self) -> str:
        ptr = self._require_ptr()
        return _read_borrowed_bytes(
            lambda out_p, out_l: self._lib.tp_policy_canonical_json(ptr, out_p, out_l),
            "tp_policy_canonical_json",
        ).decode("utf-8")

    @property
    def policy_string(self) -> str:
        """The canonical pinned `tp1:` string, with edition and checksum."""
        ptr = self._require_ptr()
        return _read_borrowed_bytes(
            lambda out_p, out_l: self._lib.tp_policy_string(ptr, out_p, out_l),
            "tp_policy_string",
        ).decode("ascii")

    @property
    def digest_hex(self) -> str:
        ptr = self._require_ptr()
        return _read_borrowed_bytes(
            lambda out_p, out_l: self._lib.tp_policy_digest_hex(ptr, out_p, out_l),
            "tp_policy_digest_hex",
        ).decode("ascii")

    def evaluate(
        self,
        input_data: str | bytes | bytearray | memoryview,
        budget: tp_budget_t,
        options: tp_report_options_t | None = None,
        *,
        encoding: str | int | None = None,
    ) -> Evaluation:
        """Evaluate text (`str` via native UTF-16 code units) or encoded bytes under this policy."""
        ptr = self._require_ptr()
        _check_budget(budget)
        if options is not None and not isinstance(options, tp_report_options_t):
            raise TypeError(f"options must be tp_report_options_t or None, got {type(options).__name__}")
        opts_ref = ctypes.byref(options) if options is not None else None
        out_eval = _TpEvaluationPtr()

        units, enc, buf, length = _input_buffer(input_data, encoding)
        if units:
            status = self._lib.tp_evaluate_utf16(
                ptr, buf, length, ctypes.byref(budget), opts_ref, ctypes.byref(out_eval)
            )
            _check_status(status, "tp_evaluate_utf16")
        else:
            status = self._lib.tp_evaluate_bytes(
                ptr, int(enc), buf, length, ctypes.byref(budget), opts_ref, ctypes.byref(out_eval)
            )
            _check_status(status, "tp_evaluate_bytes")

        if not out_eval:
            raise TextPolicyError(STATUS_INTERNAL_ERROR, "evaluation handle was NULL")
        return Evaluation(self._lib, out_eval)


def _check_budget(budget: Any) -> None:
    if not isinstance(budget, tp_budget_t):
        raise TypeError(f"budget must be tp_budget_t, got {type(budget).__name__}")


def _input_buffer(
    input_data: str | bytes | bytearray | memoryview, encoding: str | int | None
) -> tuple[bool, Encoding, Any, int]:
    """`(units, encoding, buffer, length)`: native UTF-16 code units when `units`, else encoded bytes.

    A `str` passes as native UTF-16 code units (`surrogatepass`), so lone surrogates reach the engine.
    """
    if isinstance(input_data, str):
        if encoding is not None and _normalize_encoding(encoding) != Encoding.UTF16_NATIVE:
            raise TextPolicyError(
                STATUS_INVALID_ARGUMENT,
                "str inputs use native UTF-16 code units; encode to bytes for explicit byte encodings",
            )
        codec = "utf-16-le" if sys.byteorder == "little" else "utf-16-be"
        raw: Any = input_data.encode(codec, "surrogatepass")
        enc = Encoding.UTF16_NATIVE
    elif isinstance(input_data, (bytes, bytearray, memoryview)):
        enc = _normalize_encoding(encoding)
        raw = memoryview(input_data).cast("B")
    else:
        raise TypeError(
            f"input_data must be str, bytes, bytearray, or memoryview, got {type(input_data).__name__}"
        )
    if enc == Encoding.UTF16_NATIVE:
        if len(raw) % 2 != 0:
            raise TextPolicyError(
                STATUS_INVALID_ARGUMENT,
                "utf-16-native byte input must have an even byte length",
            )
        units_len = len(raw) // 2
        units_buf = (ctypes.c_uint16 * units_len).from_buffer_copy(raw) if units_len > 0 else None
        return True, enc, units_buf, units_len
    byte_len = len(raw)
    byte_buf = (ctypes.c_uint8 * byte_len).from_buffer_copy(raw) if byte_len > 0 else None
    return False, enc, byte_buf, byte_len


def scripts(
    input_data: str | bytes | bytearray | memoryview,
    budget: tp_budget_t,
    *,
    encoding: str | int | None = None,
    lib_path: str | os.PathLike[str] | None = None,
) -> dict[str, Any]:
    """Count the scripts a text uses, from the edition's Script_Extensions data.

    Returns the `tp_scripts_*` JSON as a dict: `outcome`, `counts` (most scalars first, each with
    `scalars` and the `scripts` of one Script_Extensions value), `edition`, `encoding`,
    `exhaustion` and `usage`. A character several scripts share counts once, under all of them.
    """
    lib = _get_library(lib_path)
    _check_budget(budget)
    units, enc, buf, length = _input_buffer(input_data, encoding)
    if units:
        raw = _read_sized_bytes(
            lambda out, cap, out_l: lib.tp_scripts_utf16(buf, length, ctypes.byref(budget), out, cap, out_l),
            "tp_scripts_utf16",
            1024,
        )
    else:
        raw = _read_sized_bytes(
            lambda out, cap, out_l: lib.tp_scripts_bytes(
                int(enc), buf, length, ctypes.byref(budget), out, cap, out_l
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
    "AFFINITY_LEFT",
    "AFFINITY_NONE",
    "AFFINITY_RIGHT",
    "Affinity",
    "Budget",
    "ENCODING_UTF16_BE",
    "ENCODING_UTF16_LE",
    "ENCODING_UTF16_NATIVE",
    "ENCODING_UTF8",
    "EXHAUSTION_ALLOCATION_FAILED",
    "EXHAUSTION_CANCELLED",
    "EXHAUSTION_INPUT_BYTES",
    "EXHAUSTION_INTERNAL",
    "EXHAUSTION_NONE",
    "EXHAUSTION_OUTPUT_BYTES",
    "EXHAUSTION_WORK",
    "EXHAUSTION_WORKING_STORAGE",
    "Encoding",
    "Evaluation",
    "Exhaustion",
    "OUTCOME_INCOMPLETE",
    "OUTCOME_INVALID",
    "OUTCOME_PASS",
    "OUTCOME_REFUSE",
    "Outcome",
    "PROJECTION_AMBIGUOUS",
    "PROJECTION_DELETED_LEFT",
    "PROJECTION_DELETED_RIGHT",
    "PROJECTION_EXACT",
    "PROJECTION_INVALID",
    "PROJECTION_UNAVAILABLE",
    "Policy",
    "ProjectedSpan",
    "ProjectionKind",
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
    "STATUS_INTERNAL_ERROR",
    "STATUS_INVALID_ARGUMENT",
    "STATUS_OK",
    "STATUS_POLICY_ERROR",
    "STATUS_UNSUPPORTED",
    "Status",
    "TextPolicyError",
    "editions",
    "scripts",
    "tp_budget_t",
    "tp_projected_span_t",
    "tp_report_options_t",
]
