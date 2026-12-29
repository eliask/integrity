"""The application's own checks beside the text-policy fields: an email address by its grammar
(text-policy does not validate addresses), an account name by its grammar, and the limits of a
list of tags. Each raises ValueError with the message every prototype writes."""

from __future__ import annotations

import re

import idna

# The local part is a dot-atom of ASCII (RFC 5322 section 3.4.1); an internationalized local part
# needs SMTPUTF8 from every server on the way, which this grammar does not assume.
LOCAL = re.compile(r"[A-Za-z0-9!#$%&'*+/=?^_`{|}~-]+(\.[A-Za-z0-9!#$%&'*+/=?^_`{|}~-]+)*")
LABEL = re.compile(r"[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?")


def email_address(value: str) -> str:
    """An ASCII local part and a domain name in its IDNA (UTS #46) ASCII form."""
    local, at, domain = value.rpartition("@")
    if not at or len(local) > 64 or not LOCAL.fullmatch(local):
        raise ValueError("is not an email address with an ASCII local part [address:syntax]")
    try:
        # UTS #46 processing, nontransitional, as browsers map domain names.
        ascii_domain = idna.encode(domain, uts46=True).decode("ascii")
    except idna.IDNAError:
        ascii_domain = ""
    labels = ascii_domain.split(".")
    if not ascii_domain or len(ascii_domain) > 253 or len(labels) < 2 or not all(LABEL.fullmatch(label) for label in labels):
        raise ValueError("has a domain name that is not valid under IDNA (UTS #46) [address:domain]")
    return f"{local}@{ascii_domain}"


def account_name(value: str) -> str:
    """3 to 32 of a-z, 0-9 and _; never repaired, so the name is what was typed."""
    if not re.fullmatch(r"[a-z0-9_]{3,32}", value):
        raise ValueError("must be 3 to 32 of a-z, 0-9 and _ [account:syntax]")
    return value


def tag_list(tags: list[str], max_items: int) -> list[str]:
    """The list's own limits, over the accepted tags: at most `max_items`, none twice."""
    if len(tags) > max_items:
        raise ValueError(f"has {len(tags)} tags, at most {max_items} [tags:max]")
    first: dict[str, int] = {}
    for index, tag in enumerate(tags):
        if tag in first:
            raise ValueError(f"has the tag '{tag}' twice (items {first[tag]} and {index}) [tags:duplicate]")
        first[tag] = index
    return tags
