"""Check that docs/what-the-kernel-could-do.md states what its evidence tables compute.

Usage: uv run --offline --no-project python -I scripts/check-kernel-page.py

Each claim below is a phrase from the page with `{}` where a number goes, and the values the
tables in paste/evidence/kernel-tty/ give for those places. The check fails when the phrase is
missing or when the page's numbers differ, and names both. Every other number on the page must
be inside a claim or a declared exception (EXCEPTIONS), so a new unchecked number has to be
added here on purpose. Code spans and link targets are not read.
"""

import csv
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAGE = ROOT / "docs/what-the-kernel-could-do.md"
TABLES = ROOT / "paste/evidence/kernel-tty"

NUMBER = re.compile(r"(?<![\w.])\d+(?:,\d{3})*(?:\.\d+)?%?")
SLOT = r"(\d+(?:,\d{3})*(?:\.\d+)?)"


def table(name):
    with (TABLES / f"{name}.tsv").open(newline="", encoding="utf-8") as file:
        return list(csv.DictReader(file, delimiter="\t"))


# ---- the data

properties = table("properties")
endpoint = table("endpoint-binding")
records = table("records")
cells = table("literal-cells")
held = [row for row in table("literal-held") if row["system"] == "Linux 6.18"]
retirement = table("retirement")
cooperation = table("cooperation")
capabilities = table("capabilities")

PASTES = "text lf nul ctrl-c d o q r s u v w z ctrl-backslash del cr tab esc-end-marker high-0x83".split()
# The refusal comparator (c_broker in literal.py) lets these through; it refuses the other 15.
PASSES_REFUSAL = {"text", "lf", "tab", "high-0x83"}
SIGNAL = PASTES.index("s")  # the paste whose ^S stalls output


def prop(part, design, program, field="detail"):
    rows = [r for r in properties if r["part"] == part and r["design"] == design and r["program"] == program]
    assert len(rows) == 1, (part, design, program, len(rows))
    return rows[0][field]


def wrong_counts(detail):
    """'0/12 wrong at prompt, 12/12 wrong first paint' -> {'at prompt': (0, 12), 'first paint': (12, 12)}"""
    return {where: (int(a), int(b)) for a, b, where in re.findall(r"(\d+)/(\d+) wrong (at prompt|first paint)", detail)}


def fuzz(design_part):
    """(steps, wrong first frames) of the model-fuzz rows whose design contains design_part; they must agree."""
    found = {
        tuple(int(v) for v in re.match(r"(\d+) steps: (\d+) wrong first frames", r["detail"]).groups())
        for r in properties
        if r["part"] == "model fuzz" and design_part in r["design"]
    }
    assert len(found) == 1, (design_part, found)
    return found.pop()


def runs(path):
    return sum(int(r["runs"]) for r in endpoint if r["path"] == path)


def wrong_runs(path):
    return sum(int(r["runs"]) for r in endpoint if r["path"] == path and r["wrong_effect"] == "yes")


def cells_of(path):
    return [r for r in endpoint if r["path"] == path]


def reclamation_histories(path):
    return sum(1 for r in cells_of(path) if "reclamation violated" in r["verdicts"])


def delivered_runs(path):
    return sum(int(r["runs"]) for r in cells_of(path) if r["outcome"].startswith("took effect where authorized"))


def matrix(sender):
    rows = [r for r in cells if r["experiment"] == "matrix" and r["system"] == "Linux 6.18" and r["sender"] == sender]
    return {k: sum(int(r[k]) for r in rows) / 3 for k in ("literal", "refused", "altered", "interrupted", "unsafe", "stalled")}, rows


def derived(sender):
    rows = [r for r in cells if r["experiment"] == "derived" and r["sender"] == sender and r["unit"] == "cells"]
    return {k: sum(int(r[k]) for r in rows) for k in ("literal", "refused", "altered", "interrupted", "unsafe", "stalled")}, rows


def lit_row(label, counts):
    return [int(counts[k]) for k in ("literal", "refused", "altered", "interrupted", "unsafe", "stalled")]


def level(queue):
    return [r for r in held if r["queue"] == queue]


def held_literal(rows, key="best_existing"):
    return sum(r[key].count("L") for r in rows)


def literal_only_under_insertion(rows):
    """Cells (reader x change x paste) where insertion is literal and the best sender is not."""
    return sum(1 for r in rows for i in range(PASTE_COUNT) if r["kernel_insertion"][i] == "L" and r["best_existing"][i] != "L")


def literal_only_under_best(rows):
    """Cells where the best sender is literal and insertion is not (the reverse direction)."""
    return sum(1 for r in rows for i in range(PASTE_COUNT) if r["best_existing"][i] == "L" and r["kernel_insertion"][i] != "L")


def level_free():
    free = defaultdict(set)
    for r in held:
        free[r["queue"]].add(int(r["free_bytes"]))
    return free


def stall_cells(rows):
    return sum(1 for r in rows if r["best_existing"][SIGNAL] == "S" and r["kernel_insertion"][SIGNAL] == "S")


def rec(prop_name, case, carrier, system):
    rows = [r for r in records if r["property"] == prop_name and r["case"] == case and r["carrier"] == carrier and r["system"] == system]
    assert len(rows) == 1, (prop_name, case, carrier, system)
    return rows[0]


def coop(row_part, route, carrier):
    rows = [r for r in cooperation if r["part"] == row_part and r["route"] == route and r["carrier"] == carrier and r["trials"] == "26"]
    assert len(rows) == 1, (row_part, route, carrier)
    return rows[0]


# ---- derived values used by several claims

full = level("full")
five = level("fill:4090")
mixed = level("fill:4000+typed:90")
free = level_free()
matrix_rows = [r for r in cells if r["experiment"] == "matrix" and r["system"] == "Linux 6.18"]
readers = len({r["reader"] for r in matrix_rows})
assert {int(r["n"]) for r in matrix_rows if r["sender"] == "plain"} == {60}  # 20 pastes, three repetitions
matrix_pastes = 60 // 3
PASTE_COUNT = len(PASTES)
assert all(len(r[k]) == PASTE_COUNT for r in held for k in ("best_existing", "kernel_insertion"))
assert len(mixed) > 0, "no queue with 4,000 queued bytes plus 90 begun"

private, private_raw, shared, shared_raw = "message", "message-unvalidated", "message-shared", "message-shared-unvalidated"
histories = {len(cells_of(p)) for p in (private, private_raw, shared, shared_raw)}
assert histories == {23}, histories

plain_generation = Counter((r["wrong_effect"], r["kernel_generation_modelled"].split()[0]) for r in cells_of("plain-pty"))
prevents = sum(v for (w, g), v in plain_generation.items() if w == "yes" and g == "prevents")
misses = sum(v for (w, g), v in plain_generation.items() if w == "yes" and g == "misses")
needless = sum(v for (w, g), v in plain_generation.items() if w == "no" and g == "needless")

broker_wrong = Counter((r["history"], r["variant"]) for r in cells_of("broker") if r["wrong_effect"] == "yes")
def relay_lost_delivered():
    """Runs where the relay reported the paste expired but the private endpoint delivered it."""
    key = lambda r: (r["history"], r["variant"], r["transition"], r["queue"])
    delivered = {key(r) for r in cells_of(private) if r["outcome"].startswith("took effect where authorized")}
    return sum(int(r["runs"]) for r in cells_of("broker") if r["outcome"].startswith("no effect; reported expired") and key(r) in delivered)


broker_samegroup = broker_wrong[("handoff", "input-samegroup")] * 5
broker_exec = broker_wrong[("expiry", "exec-input")] * 5
broker_race = broker_wrong[("expiry", "input-race")] * 5
broker_prompt = sum(v for (h, _), v in broker_wrong.items() if h == "prompts") * 5

remote_ops = {
    next(p for p in ("reader tcflush", "reader tcsetattr", "reader toggles ICANON", "remote mode switched", "last close of the slave") if r["case"].startswith(p))
    for r in records
    if r["property"] == "retention" and r["carrier"] == "remote" and r["case"] != "reader closes with a record queued" and "sender closes" not in r["case"]
    and "change of reader" not in r["case"] and "record kept: false" in r["result"]
}
remote_cut = int(re.search(r"send returned (\d+)", rec("publication", "one 20000-byte record in one attempt", "remote", "OpenBSD 7.7")["result"]).group(1))
remote_fault = int(re.search(r"reader gets \[(\d+)\]", rec("publication", "source faults after 150 of 300 bytes", "remote", "OpenBSD 7.7")["result"]).group(1))
seq_caps = re.search(r"\((\d+) bytes on Linux, (\d+) on OpenBSD\)", next(r for r in records if r["property"] == "obligations" and r["carrier"] == "seqpacket")["result"]).groups()
adapter_lines = int(next(r for r in records if r["property"] == "obligations" and r["carrier"] == "seqpacket")["n"])
order_trials = {int(r["n"].split()[0]) for r in records if r["case"] == "keys and records both carried on the channel" and r["carrier"] == "seqpacket"}
assert len(order_trials) == 1
order = order_trials.pop()

disposition = {k: (sum(1 for r in retirement if r["reference_design"] == k), sum(int(r["lines"]) for r in retirement if r["reference_design"] == k)) for k in ("disappears", "migrates", "intrinsic")}
total_rows, total_lines = len(retirement), sum(int(r["lines"]) for r in retirement)
gated = [r for r in retirement if r["open_population"] != "stays"]
retires = [r for r in retirement if r["closed_linux_stack"].startswith("retires")]
basis = Counter(r["established_by"] for r in retirement)

side_routes = {r["route"] for r in cooperation if r["part"] == "history" and r["carrier"] == "side" and r["trials"] == "26" and r["result"] == "26 of 26 pass"}
inband_failures = [r for r in cooperation if r["part"] == "history" and r["carrier"] == "apc" and r["trials"] == "26" and r["result"] == "0 of 26 pass"]
unchanged_denominators = {re.search(r"/(\d+) histories", r["runs"]).group(1) for r in capabilities if r["row_kind"] == "unchanged"}
necessary = [c for c in ("boundaries", "lifetime", "validation", "completion") if any(r["row_kind"] == "history" and r["removed_capability"] == c and r["judgments_violated"] for r in capabilities)]

# ---- the claims: (name, phrase with {} slots, values)

# Each value must come from a helper whose name states its population, predicate, direction and
# unit. A number that matches under a different predicate is a wrong check, not a pass.
CLAIMS = []
UNSUPPORTED = []


def require(ok, statement):
    """A statement the page makes in words, which the tables must support."""
    if not ok:
        UNSUPPORTED.append(statement)


def claim(name, phrase, *values):
    CLAIMS.append((name, phrase, list(values)))


WORDS = {5: "five", 6: "six"}


def row(*parts):
    return "| " + " | ".join(parts) + " |"


# Property store
rapid = lambda design, program: wrong_counts(prop("real rapid", design, program))
naive_app = rapid("application restoration", "naive")["first paint"]
naive_service = rapid("observing service (unchanged programs)", "naive")["first paint"]
flips = {wrong_counts(r["detail"])["at prompt"] for r in properties if r["part"] == "real attribution" and "flip lag" in r["program"] and "id" not in r["program"]}
flips_id = {wrong_counts(r["detail"])["at prompt"] for r in properties if r["part"] == "real attribution" and "flip-id" in r["program"]}
assert len(flips) == 1 and len(flips_id) == 1
flips_wrong, flips_tagged = flips.pop(), flips_id.pop()
claim("naive program, first frame after suspend and resume", "wrong at the first painted frame in {} of {} suspend and resume cycles", *naive_app)
claim("service charges the shell's hand-off to the job", "was charged to the job ({} of {} wrong)", *naive_service)
claim("service charges a stopping program's request to the shell", "request to the shell ({} of {})", *flips_wrong)
claim("tagged requests, suspend and resume", "tagged with the sender's process group were wrong {} of {} and {} of {}",
      rapid("observing service (unchanged programs)", "naive-id")["first paint"][0], naive_service[1], flips_tagged[0], flips_tagged[1])
steps, late_wrong = fuzz("one frame late")
claim("model steps", "In {} randomised model steps, a service one frame late painted {} wrong first frames", steps, late_wrong)
require(fuzz("foreground activation, automatic lifetime (")[1] == 0, "a service that reads the foreground group painted no wrong first frame")
claim("service that reads the foreground", "one that reads the foreground group before forwarding painted none")

# Proposals table
claim("proposals: endpoint runs", "no wrong effect in {} runs", runs(private))
claim("proposals: literal cells", "all {} reader and paste cells, {} of them literal", readers * matrix_pastes, derived("best-existing")[0]["literal"])
claim("proposals: stall cells", "with no literal sender, plus up to {}", stall_cells(full))

# Foreground generation
per_cell = {int(r["runs"]) for r in endpoint}
assert len(per_cell) == 1
claim("cell count and runs", "Each of the {} cells ran {} times", len(endpoint), per_cell.copy().pop())
claim("controlled comparison", "the same {} histories, {} runs each", len(cells_of(private)), per_cell.copy().pop())
for label, path, validates in (("Private (one per program instance)", private, "yes"), ("Private", private_raw, "no"), ("Shared (one for the view)", shared, "yes"), ("Shared", shared_raw, "no")):
    claim(f"endpoint table: {label}, validates {validates}", row(label, validates, "{}/{}", "{}/{}", "{}/{}"),
          wrong_runs(path), runs(path), delivered_runs(path), runs(path), reclamation_histories(path), len(cells_of(path)))
claim("unvalidated private endpoint wrong effects", "without validation a private endpoint had {} wrong effects", wrong_runs(private_raw))
require(all(r["history"] == "prompts" and "later interaction" in r["outcome"] for r in cells_of(private_raw) if r["wrong_effect"] == "yes"),
        "the private endpoint without validation went wrong only on a new prompt in the same recipient")
claim("unvalidated shared endpoint wrong effects", "and a shared one {}", wrong_runs(shared_raw))
claim("shared endpoint reclamation", "the next reader got the paste in {} of {} histories", reclamation_histories(shared), len(cells_of(shared)))
claim("shared endpoint deliveries", "to its recipient in {} runs against {}", delivered_runs(shared), delivered_runs(private))
claim("relay wrong effects", "had a wrong effect in {} of {} runs: exec {}, a child in the same group {}, a prompt that looks the same {}, a successor reading first {}",
      wrong_runs("broker"), runs("broker"), broker_exec, broker_samegroup, broker_prompt, broker_race)
claim("relay flush losses", "losing {} pastes the endpoint delivered", relay_lost_delivered())
claim("plain tty wrong effects", "A plain tty: {} of {}", wrong_runs("plain-pty"), runs("plain-pty"))
claim("kernel generation", "would prevent the wrong effect in {} of the {} cells that had one, miss the other {}, and refuse a correct delivery in {} further cells",
      prevents, prevents + misses, misses, needless)

# Records
claim("keys and records on one channel", "kept sent order in {} of {} trials", order, order)
claim("adapter size", "The {}-line adapter", adapter_lines)
claim("socket caps", "Records are capped at {} bytes on Linux and {} on OpenBSD", int(seq_caps[0]), int(seq_caps[1]))
claim("remote mode cut", "returns a short count at {} bytes", remote_cut)
claim("remote mode fault", "publishes a {}-byte record when the source faults", remote_fault)
claim("remote mode retention", f"loses a queued record to all {WORDS[len(remote_ops)]} reader-side operations tried")
require("the two are the same observation" in rec("extent", "empty record against end of input", "seqpacket", "Linux 6.18")["result"],
        "on Linux an empty record and end of input look the same")
require("never arrives" in rec("extent", "empty record against end of input", "seqpacket", "OpenBSD 7.7")["result"],
        "on OpenBSD an empty record never arrives")
require("short count" in rec("publication", "largest record one attempt takes", "remote", "OpenBSD 7.7")["result"],
        "OpenBSD remote mode returns a short count when it cuts a record")
require(re.search(r"short buffer reads \[40/T", rec("extent", "100-byte record into a 40-byte buffer; 16-byte record into a 16-byte buffer", "seqpacket", "Linux 6.18")["result"]),
        "a record larger than the reader's buffer is cut and flagged as truncated")
for system in ("Linux 6.18", "OpenBSD 7.7"):
    for case in ("source faults after 150 of 300 bytes",):
        require("reader gets [none]" in rec("publication", case, "seqpacket", system)["result"], f"nothing is published when the source faults mid-copy ({system})")

# Literal input: the sender table
claim("nine readers, pastes, cells, trials", "by {} pastes: {} cells, {} trials (five senders, three repetitions)",
      matrix_pastes, readers * matrix_pastes, int(sum(int(r["n"]) for r in cells if r["experiment"] == "matrix" and r["system"] == "Linux 6.18" and r["sender"] in ("plain", "vlnext", "extproc", "broker", "tiocsti"))))
assert readers == 9 and matrix_pastes == PASTE_COUNT + 1  # the extra matrix paste is the 5,000-byte line, which the held run leaves out
broker_counts, broker_rows = matrix("broker")
claim("plain write row", row("Plain write", *["{}"] * 6), *lit_row("plain", matrix("plain")[0]))
claim("refusal row", row("Refuse C0 controls except TAB and LF, and DEL", *["{}"] * 6), *lit_row("broker", broker_counts))
best = derived("best-existing")[0]
claim("best existing row", row("Best existing sender", *["{}"] * 6), *lit_row("best", best))
kernel = derived("kernel-literal")[0]
claim("kernel insertion row", row("Kernel insertion (deduced)", *["{}"] * 6), *lit_row("kernel", kernel))
require(best == kernel, "the best existing sender and kernel insertion agree in every matrix cell")
claim("refusal unsafe cells", "its {} unsafe cells are all LF", broker_counts["unsafe"])
require({(r["reader"], p.split("=")[0]) for r in broker_rows if int(r["unsafe"]) for p in r["not_literal_pastes"].split() if p.endswith("=unsafe")} == {
    (reader, "lf") for reader in ("bash-read", "bash-read-s", "zsh-read", "python-input", "python-readline")},
        "the refusal comparator's unsafe cells are all LF, in bash read, read -s, zsh read, Python input() and Python readline")
claim("insertion matches best existing", "matches insertion in all {} cells, and only {} are literal under either", readers * matrix_pastes, best["literal"])
claim("other cells", "Of the other {}, {} are the reader's own interpretation", readers * matrix_pastes - best["literal"], readers * matrix_pastes - best["literal"] - best["refused"])
claim("refused cells", "and {} are refusals of lines over", best["refused"])

# Literal input: held delivery
claim("held pairs", "{} cells ({} reader and change pairs by {} pastes", len(full) * PASTE_COUNT, len(full), PASTE_COUNT)
claim("held changes", f"changed the reader's settings {WORDS[len({r['change'] for r in held}) - 1]} ways")
claim("held literal at full queue", "is literal in {} cells and kernel insertion, deduced from the no-change control, in {}", held_literal(full), held_literal(full, "kernel_insertion"))
claim("held gains and losses", "Insertion gains {} cells and loses {} (", literal_only_under_insertion(full), literal_only_under_best(full))
claim("held net", "), a net {}.", literal_only_under_insertion(full) - literal_only_under_best(full))
by_change = Counter()
for r in full:
    by_change[r["change"]] += sum(1 for i in range(PASTE_COUNT) if r["kernel_insertion"][i] == "L" and r["best_existing"][i] != "L")
claim("held gains", "The {} are IEXTEN off", literal_only_under_insertion(full))
claim("held cells per level", "(cells out of {} each)", len(full) * PASTE_COUNT)
claim("held gains by change", "IEXTEN off ({}), an editor taking over from canonical mode ({}) and EXTPROC reset by the reader ({})",
      by_change["iexten-off"], by_change["icanon-on-to-off"], by_change["extproc-set-then-reset"])
claim("stall cells in a full queue", "stalls output under every sender in {} more", stall_cells(full))
claim("stall cells in the proposals and contracts", "plus {} to {} ", min(v for v in (stall_cells(level(q)) for q in free) if v), stall_cells(full))
fits = min(next(iter(free[q])) for q in free if literal_only_under_insertion(level(q)) == 0)
five_nine = sorted(next(iter(free[q])) for q in free if literal_only_under_insertion(level(q)) == literal_only_under_insertion(five))
two_full = sorted(next(iter(free[q])) for q in free if literal_only_under_insertion(level(q)) == literal_only_under_insertion(full))
assert five_nine == [5, 5, 9] and two_full == [0, 2], (five_nine, two_full)
claim("held table: fits", row("The whole paste fits ({} bytes or more)", "{}", "{}", "{}"), fits, held_literal(level("empty")), held_literal(level("empty"), "kernel_insertion"), literal_only_under_insertion(level("empty")))
claim("held table: 5 or 9 bytes", row("{} or {} bytes", "{}", "{}", "{}"), five_nine[0], five_nine[2], held_literal(five), held_literal(five, "kernel_insertion"), literal_only_under_insertion(five))
claim("held table: 2 bytes or full", row("{} bytes, or full", "{}", "{}", "{}"), two_full[1], held_literal(full), held_literal(full, "kernel_insertion"), literal_only_under_insertion(full))
for queue in sorted({r["queue"] for r in held}):
    rows_at = level(queue)
    control = {r["reader"]: r["best_existing"] for r in rows_at if r["change"] == "none"}
    require(all(r["kernel_insertion"] == control[r["reader"]] for r in rows_at),
            f"insertion's column is the no-change control's best-sender outcome, cell for cell ({queue})")
OUTCOME = {"L": "Literal", "A": "Altered", "U": "Unsafe", "S": "Stalled", "I": "Interrupted", "R": "Refused"}
transitions = Counter((r["best_existing"][i], r["kernel_insertion"][i]) for r in full for i in range(PASTE_COUNT))
claim("full-queue cells whose outcome changes under insertion", "insertion changes the outcome in {} of {} cells",
      sum(n for (b, k), n in transitions.items() if b != k), len(full) * PASTE_COUNT)
shown = [("A", "L"), ("U", "L"), ("S", "L"), ("I", "L"), ("U", "A"), ("I", "A"), ("S", "A"), ("L", "A"), ("L", "U")]
require({bk for bk, n in transitions.items() if bk[0] != bk[1]} == set(shown), "the transition table lists every outcome change in the full queue")
for b, k in shown:
    claim(f"transition {b} to {k} (cells, full queue)", row(OUTCOME[b], OUTCOME[k], "{}"), transitions[(b, k)])
regressions = sorted((r["reader"], r["change"], PASTES[i]) for r in full for i in range(PASTE_COUNT) if r["best_existing"][i] == "L" and r["kernel_insertion"][i] == "U")
require(regressions == [("python-readline", "icanon-on-to-off", p) for p in ("cr", "lf", "o")],
        "the literal-to-unsafe cells are LF, CR and ^O into Python readline after ICANON on to off")
claim("unread guard", "refuses all {} cells at 5 free", sum(r["guard_unread"].count("R") for r in five))
claim("room guard", "and refuses {} of {}. The count is", sum(r["guard_room"].count("R") for r in five), len(five) * PASTE_COUNT)
claim("mixed queue", "(4,000 queued bytes plus 90 begun)")
outcome_differs_and_refused = lambda rows, key: sum(1 for r in rows for i in range(PASTE_COUNT) if r["best_existing"][i] != r["kernel_insertion"][i] and r[key][i] == "R")
outcome_differs_mixed = sum(1 for r in mixed for i in range(PASTE_COUNT) if r["best_existing"][i] != r["kernel_insertion"][i])
claim("room guard in the mixed queue", "the room guard saw {} of {} risk cells", outcome_differs_and_refused(mixed, "guard_room"), outcome_differs_mixed)
require(outcome_differs_and_refused(mixed, "guard_unread") == outcome_differs_mixed, "the unread-count guard sees every risk cell")
withheld = sum(1 for r in five for i in range(PASTE_COUNT) if r["guard_room"][i] == "R" and r["best_existing"][i] == "L")
claim("EXTPROC probe guard", "the guard then sees {} of {} but withholds {} of the {} pastes the best sender delivers literally ({}%)",
      outcome_differs_and_refused(five, "guard_room"), outcome_differs_mixed, withheld, held_literal(five), round(100 * withheld / held_literal(five)))
refused_pastes = sum(1 for p in PASTES if p not in PASSES_REFUSAL)

# The contracts table
claim("contract: faithful", "Insertion is literal where the best sender is not in {} cells when the whole paste fits, {} with {} or {} bytes free, {} with {} free or full; the reverse in {} with {} free or full",
      literal_only_under_insertion(level("empty")), literal_only_under_insertion(five), five_nine[0], five_nine[2], literal_only_under_insertion(full), two_full[1], literal_only_under_best(full), two_full[1])
require(literal_only_under_best(five) == 0, "with 5 or 9 bytes free the best sender is never literal where insertion is not")
claim("contract: available", "refuses {} of {} matrix cells and {} of {} held", broker_counts["refused"], readers * matrix_pastes, refused_pastes * len(full), len(full) * PASTE_COUNT)
claim("contract: safe", "left {} unsafe cells", broker_counts["unsafe"])
claim("contract: room guard", "the room guard refuses {} of {} at 5 free", sum(r["guard_room"].count("R") for r in five), len(five) * PASTE_COUNT)

# Architectures
claim("histories", "across {} histories", int(next(iter(unchanged_denominators))))
assert len(unchanged_denominators) == 1 and len(necessary) == 4
claim("operation across routes", "ran unchanged ({} of {} histories) through real", int(coop("history", "ssh", "apc")["result"].split()[0]), int(coop("history", "ssh", "apc")["trials"]))
require(coop("history", "tmux-pt", "apc")["result"] == "26 of 26 pass", "tmux with allow-passthrough passes all histories in band")
claim("routes", "through all {} routes", len(side_routes))
require({r["route"] for r in inband_failures} >= {"tmux", "screen", "zellij"}, "default tmux, Screen and Zellij fail every history in band")
require(all("TimeoutError" in r["detail"] for r in inband_failures), "in-band failures are replies that cannot get out")
require(next(r for r in cooperation if r["route"] == "ssh" and r["carrier"] == "bracketed paste" and r["cell"] == "ssh-escape")["result"] == "link-closed",
        "a pasted CR ~ . ends an ssh connection in band")
require(next(r for r in cooperation if r["id"] == "C165")["result"] == "pass", "the same bytes are applied as data as an operation")

# Retirement
claim("retirement totals", "We counted {} mechanisms, {} cited lines, in {} terminals", total_rows, total_lines, len({r["component"] for r in retirement}))
claim("retirement disappears share", "{}% of them ({} of {}) would be unnecessary", round(100 * disposition["disappears"][0] / total_rows), disposition["disappears"][0], total_rows)
for label, key in (("Disappears", "disappears"), ("Migrates to a shared session or the application", "migrates"), ("Intrinsic: remains whatever is built", "intrinsic")):
    claim(f"retirement table: {key}", row(label, "{}", "{}"), *disposition[key])
claim("retirement table: total", row("Total", "{}", "{}"), total_rows, total_lines)
claim("rows concerning the tty", "{} rows ({} lines) concern the tty's reading", len(gated), sum(int(r["lines"]) for r in gated))
claim("other rows", "The other {} guard framing", total_rows - len(gated))
claim("kernel-only adoption", row("Kernel only", "{} of {} rows", "0"), 0, total_rows)
require(len(retires) == 1, "exactly one row retires on a closed Linux stack")
claim("beyond terminals", row("plus multiplexers, then shells", "0 more", "0 more"))
claim("plus terminals", row("plus terminals", "0 (the {} rows are gated, not deleted)", "{} row, {} lines ({}%)"), len(gated), len(retires), int(retires[0]["lines"]), round(100 * int(retires[0]["lines"]) / total_lines, 1))
require("VINTR" in retires[0]["reason"] and retires[0]["component"] == "xterm", "the one retiring row is xterm's control set")
claim("row calls", "{} are read from source, {} measured, {} deduced and {} open", basis["source"], basis["measured"], basis["deduction"], basis["open"])

# ---- declared exceptions: numbers the tables cannot support, with the reason

EXCEPTIONS = [
    ("17,442", "trial count from raw rows kept outside git"),
    ("44 of 120", "trial count from raw rows kept outside git"),
    ("In 105 of them the other existing sender would have been literal and in 12 neither would", "needs each existing sender's own outcome, kept in raw rows"),
    ("12 held-delivery cells", "same: cells with no literal sender, from raw rows"),
    ("12 cells plus", "same"),
    ("18 further combinations", "not-applicable combinations are not rows in the table"),
    ("under 60 lines", "line count of `Ownerd` in props/real.py, source not a table"),
    ("50 to 150 lines of Rust for Zellij, 150 to 300 of C for tmux", "estimate by analogy, not measured"),
    ("4,095", "Linux canonical line limit, a kernel constant"),
    ("vim 9.1", "tool version, in the run environment"),
    ("OpenSSH 10.2", "tool version"),
    ("tmux 3.6", "tool version"),
    ("Linux v6.18", "kernel release; the tables name it in the system column"),
    ("OpenBSD 7.7", "kernel release; the tables name it in the system column"),
    ("Linux 6.18", "kernel release; the tables name it in the system column"),
    ("high-0x83", "paste name from the table's own list"),
    ("U+0003", "a code point, not a count"),
    ("An empty record reads as 0, the same as end of input", "the read() return value, from the table's extent rows"),
    ("The count is 0 for a begun, unsubmitted line", "unread count of a begun canonical line, from raw rows"),
]


def fill(phrase, values):
    for value in values:
        phrase = phrase.replace("{}", f"{value:,}" if isinstance(value, int) else f"{value:g}", 1)
    return phrase


def mask(text):
    """Blank code spans and link targets, keeping every offset."""
    def blank(match):
        return re.sub(r"[^\n]", " ", match.group(0))
    text = re.sub(r"`[^`\n]*`", blank, text)
    return re.sub(r"\]\([^)\n]*\)", blank, text)


def main():
    source = PAGE.read_text(encoding="utf-8")
    text = mask(source)
    covered = [False] * len(text)
    problems = []

    def line_of(index):
        return text.count("\n", 0, index) + 1

    for name, phrase, values in CLAIMS:
        parts = phrase.split("{}")
        if len(parts) - 1 != len(values):
            problems.append(f"claim '{name}': {len(parts) - 1} slots but {len(values)} values (a mistake in this script)")
            continue
        pattern = SLOT.join(re.escape(part) for part in parts)
        matches = list(re.finditer(pattern, text))
        if not matches:
            expected = fill(phrase, values)
            problems.append(f"claim '{name}': the page has no phrase of the form \"{phrase}\"; the tables give \"{expected}\"")
            continue
        for match in matches:
            for index in range(match.start(), match.end()):
                covered[index] = True
            if values:
                found = [float(g.replace(",", "")) for g in match.groups()]
                if found != [float(v) for v in values]:
                    problems.append(f"claim '{name}', line {line_of(match.start())}: the page says \"{match.group(0)}\", "
                                    f"the tables give \"{fill(phrase, values)}\"")

    for phrase, reason in EXCEPTIONS:
        matches = list(re.finditer(re.escape(phrase), text))
        if not matches:
            problems.append(f"exception \"{phrase}\" ({reason}) is no longer on the page; remove it")
        for match in matches:
            for index in range(match.start(), match.end()):
                covered[index] = True

    for match in NUMBER.finditer(text):
        if not all(covered[match.start():match.end()]):
            start = text.rfind("\n", 0, match.start()) + 1
            context = text[max(start, match.start() - 40):match.end() + 30].replace("\n", " ")
            problems.append(f"line {line_of(match.start())}: number {match.group(0)!r} is neither checked nor a declared exception: ...{context.strip()}...")

    problems += [f"the tables do not support: {statement}" for statement in UNSUPPORTED]
    for problem in problems:
        print(problem)
    if problems:
        print(f"{len(problems)} problem(s) in {PAGE.relative_to(ROOT)}")
        return 1
    print(f"{PAGE.relative_to(ROOT)}: {len(CLAIMS)} claims and {len(EXCEPTIONS)} declared exceptions hold.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
