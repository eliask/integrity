"""Runs the shared field table through Pydantic, FastAPI and Django forms, each fed by the binding's
field validator, and writes what each library reported, normalized, one line per case, to
OUT/py-LIBRARY.jsonl, and the error one library shows for one case to OUT/py-LIBRARY.txt.

    python -I run.py REPO OUT     (REPO: the repository; OUT: a writable directory)
"""

from __future__ import annotations

import asyncio
import json
import sys
from pathlib import Path
from typing import Annotated, Any

REPO, OUT = Path(sys.argv[1]), Path(sys.argv[2])
sys.path[:0] = [str(REPO / "text-policy-ffi/bindings/python"), str(Path(__file__).resolve().parent)]

import django  # noqa: E402
from django.conf import settings  # noqa: E402

settings.configure(USE_I18N=False)
django.setup()

from django import forms  # noqa: E402
from django.utils.datastructures import MultiValueDict  # noqa: E402
from fastapi import FastAPI  # noqa: E402
from pydantic import AfterValidator, BaseModel, ValidationError, create_model  # noqa: E402

import app  # noqa: E402
import text_policy as tp  # noqa: E402

TABLE = REPO / "examples/integrations/fields"
FIELDS = {field["name"]: field for field in json.loads((TABLE / "fields.json").read_text(encoding="utf-8"))["fields"]}
CASES = json.loads((TABLE / "cases.json").read_text(encoding="utf-8"))
TAGS = FIELDS["tags"]

# The validator of each field: the binding's for a policy field, the application's for the others.
VALIDATORS: dict[str, Any] = {
    name: tp.TextPolicy(field["pinned"], max_input=field["max_input"]) for name, field in FIELDS.items() if "pinned" in field
}
VALIDATORS["email_address"] = app.email_address
VALIDATORS["account_name"] = app.account_name


def pydantic_type(name: str) -> Any:
    """The annotation a model declares for the field."""
    if name == "tags":
        item = pydantic_type(TAGS["item"])
        return Annotated[list[item], AfterValidator(lambda tags: app.tag_list(tags, TAGS["max_items"]))]  # type: ignore[valid-type]
    validator = VALIDATORS[name]
    return Annotated[str, validator] if isinstance(validator, tp.TextPolicy) else Annotated[str, AfterValidator(validator)]


MODELS = {name: create_model(f"Form_{name}", value=(pydantic_type(name), ...)) for name in FIELDS}


def value_of(case: dict[str, Any]) -> Any:
    value = case["input"]
    return value["repeat"] * value["times"] if isinstance(value, dict) else value


def messages(error: dict[str, Any]) -> list[str]:
    # A text-policy error holds every violation, one per line; Pydantic prefixes ValueError's text.
    return error["msg"].removeprefix("Value error, ").split("\n")


def normalized(case: dict[str, Any], errors: list[tuple[list[Any], list[str]]] | None, value: Any) -> str:
    """What a library reported, in the form every prototype writes: the value, or messages by path."""
    name = f"{case['field']}/{case['case']}"
    if errors is None:
        return json.dumps({"case": name, "outcome": "pass", "value": value}, ensure_ascii=False, separators=(",", ":"))
    by_path: dict[str, list[str]] = {}
    for path, found in errors:
        by_path.setdefault(json.dumps(path, separators=(",", ":")), []).extend(found)
    grouped = [{"path": json.loads(path), "messages": found} for path, found in sorted(by_path.items())]
    return json.dumps({"case": name, "outcome": "refuse", "errors": grouped}, ensure_ascii=False, separators=(",", ":"))


def run_pydantic(case: dict[str, Any]) -> tuple[Any, Any, str | None]:
    try:
        model: BaseModel = MODELS[case["field"]](value=value_of(case))
    except ValidationError as error:
        found = [(list(item["loc"][1:]), messages(item)) for item in error.errors()]
        return found, None, str(error)
    return None, model.value, None  # type: ignore[attr-defined]


# FastAPI: one route per field taking the field's model as its JSON body, called in-process over
# ASGI, so the 422 response is FastAPI's own.
api = FastAPI()
for _name, _model in MODELS.items():

    def _route(body: Any) -> dict[str, Any]:
        return {"value": body.value}

    _route.__annotations__["body"] = _model
    api.post(f"/{_name}")(_route)


async def asgi_post(path: str, body: bytes) -> tuple[int, bytes]:
    pending = [{"type": "http.request", "body": body, "more_body": False}]
    sent: list[dict[str, Any]] = []
    scope = {
        "type": "http", "asgi": {"version": "3.0"}, "http_version": "1.1", "method": "POST",
        "scheme": "http", "path": path, "raw_path": path.encode(), "query_string": b"", "root_path": "",
        "headers": [(b"content-type", b"application/json"), (b"content-length", str(len(body)).encode())],
        "server": ("testserver", 80), "client": ("testclient", 50000),
    }

    async def receive() -> dict[str, Any]:
        return pending.pop(0) if pending else {"type": "http.disconnect"}

    async def send(message: dict[str, Any]) -> None:
        sent.append(message)

    await api(scope, receive, send)
    status = next(message["status"] for message in sent if message["type"] == "http.response.start")
    return status, b"".join(message.get("body", b"") for message in sent if message["type"] == "http.response.body")


def run_fastapi(case: dict[str, Any]) -> tuple[Any, Any, str | None]:
    body = json.dumps({"value": value_of(case)}).encode()
    status, raw = asyncio.run(asgi_post(f"/{case['field']}", body))
    response = json.loads(raw)
    if status == 200:
        return None, response["value"], None
    if status != 422:
        raise RuntimeError(f"{case['field']}/{case['case']}: HTTP {status}")
    found = [(list(item["loc"][2:]), messages(item)) for item in response["detail"]]
    return found, None, f"HTTP {status}\n{json.dumps(response, indent=2, ensure_ascii=False)}"


# Django: a form whose field keeps the text as typed (strip=False, and the policy decides whether
# empty is allowed), and whose clean_value admits it, one error per violation. Django's form errors
# have no place for a list item, so an item's errors say which item they are.
class TagsField(forms.Field):
    widget = forms.MultipleHiddenInput


def django_form(name: str) -> type[forms.Form]:
    def admit(value: str) -> str:
        try:
            return VALIDATORS[name](value)
        except tp.FieldRefused as refused:
            raise forms.ValidationError(
                [forms.ValidationError(tp.format_violation(found), code=found["id"]) for found in refused.violations]
            ) from None
        except ValueError as error:
            raise forms.ValidationError(str(error)) from None

    class Form(forms.Form):
        value = TagsField(required=False) if name == "tags" else forms.CharField(required=False, strip=False)

        def clean_value(self) -> Any:
            value = self.cleaned_data["value"]
            if name != "tags":
                return admit(value)
            item = VALIDATORS[TAGS["item"]]
            accepted, problems = [], []
            for index, entry in enumerate(value or []):
                try:
                    accepted.append(item(entry))
                except tp.FieldRefused as refused:
                    problems += [f"[{index}] {tp.format_violation(found)}" for found in refused.violations]
            if problems:
                raise forms.ValidationError(problems)
            try:
                return app.tag_list(accepted, TAGS["max_items"])
            except ValueError as error:
                raise forms.ValidationError(str(error)) from None

    return Form


FORMS = {name: django_form(name) for name in FIELDS}


def run_django(case: dict[str, Any]) -> tuple[Any, Any, str | None]:
    value = value_of(case)
    form = FORMS[case["field"]](data=MultiValueDict({"value": value if isinstance(value, list) else [value]}))
    if form.is_valid():
        return None, form.cleaned_data["value"], None
    found: list[tuple[list[Any], list[str]]] = []
    for message in form.errors["value"]:
        if message.startswith("["):
            index, _, rest = message[1:].partition("] ")
            found.append(([int(index)], [rest]))
        else:
            found.append(([], [message]))
    return found, None, form.errors.as_text()


SAMPLE = "display_name/bidi_override"
for library, run in (("pydantic", run_pydantic), ("fastapi", run_fastapi), ("django", run_django)):
    lines, sample = [], None
    for case in CASES:
        errors, value, shown = run(case)
        lines.append(normalized(case, errors, value))
        if f"{case['field']}/{case['case']}" == SAMPLE:
            sample = shown
    (OUT / f"py-{library}.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")
    (OUT / f"py-{library}.txt").write_text(f"{sample}\n", encoding="utf-8")
