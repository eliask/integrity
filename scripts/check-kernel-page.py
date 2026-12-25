"""Check that the kernel page and the prototype case study state what their evidence tables compute.

Usage: uv run --offline --no-project python -I scripts/check-kernel-page.py

Each claim below is a phrase from a page with `{}` where a number goes, and the values the
tables in paste/evidence/kernel-tty/ give for those places. The check fails when the phrase is
missing or when the page's numbers differ, and names both. On the two docs pages every other
number must be inside a claim or a declared exception, so a new unchecked number has to be added
here on purpose. In the two READMEs only the kernel summary and same-version comparison,
respectively, are checked. Code spans, link targets and list markers are not read.
"""

import csv
import re
import sys
import tomllib
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
KERNEL_PAGE = ROOT / "docs/what-the-kernel-could-do.md"
CASE_PAGE = ROOT / "docs/predicting-an-interface-before-it-exists.md"
README = ROOT / "README.md"
TABLES = ROOT / "paste/evidence/kernel-tty"
LITERAL_PROTOTYPE = ROOT / "paste/experiments/operation-model/literal-prototype"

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
held_systems = table("literal-held")
held = [row for row in held_systems if row["system"] == "Linux 6.18"]
prototype_ordinary = table("prototype/cells-ordinary")
prototype_held = table("prototype/cells-held")
held_variant = table("prototype-held/cells-held")
d1_held = table("prereg/d1-held")
retirement = table("retirement")
reach_observed = table("reach/observed")
reach_carriers = {r["cell"]: r for r in table("prereg-reach/carriers")}
cooperation = table("cooperation")
capabilities = table("capabilities")
with (ROOT / "paste/data/findings.toml").open("rb") as file:
    findings = tomllib.load(file)["findings"]

PASTES = "text lf nul ctrl-c d o q r s u v w z ctrl-backslash del cr tab esc-end-marker high-0x83".split()
# The refusal comparator (c_broker in literal.py) lets these through; it refuses the other 15.
PASSES_REFUSAL = {"text", "lf", "tab", "high-0x83"}
PROTOTYPE_PASTES = [p if len(p) > 1 else "ctrl-" + p for p in PASTES]  # the prototype tables spell the control pastes out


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


def runs_of_path_ending_with_outcome(path, outcome_prefix):
    """Runs of one path whose recorded outcome starts with this text."""
    return sum(int(r["runs"]) for r in cells_of(path) if r["outcome"].startswith(outcome_prefix))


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


# The prototype ran five queue levels, named here as the published held table names them.
PROTOTYPE_LEVELS = {"fill:4095": "full", "fill:4093": "fill:4093", "fill:4090": "fill:4090", "fill:4086": "fill:4086", "fill:4000+typed:90": "fill:4000+typed:90"}
HELD_CHANGE = {"noop": "none", "icanon-off": "icanon-on-to-off", "icanon-on": "icanon-off-to-on", "iexten-off": "iexten-off",
               "isig-off": "isig-off", "isig-on": "isig-on", "extproc-reset": "extproc-set-then-reset"}
published_held = {(r["queue"], r["reader"], r["change"]): r for r in held}


def prototype_level(queue):
    return [r for r in prototype_held if r["queue"] == queue]


def held_key(row):
    return PROTOTYPE_LEVELS[row["queue"]], row["reader"], HELD_CHANGE[row["transition"]]


def best_existing_letter(row):
    """The best existing sender's outcome in this prototype cell, from the published held table."""
    published = published_held[held_key(row)]
    return published["best_existing"][PROTOTYPE_PASTES.index(row["paste"])]


def cells_with_prototype(rows, letter):
    return sum(1 for r in rows if r["prototype"] == letter)


def cells_with_best_existing(rows, letter):
    return sum(1 for r in rows if best_existing_letter(r) == letter)


def cells_literal_under_prototype_not_under_best_existing(rows):
    return sum(1 for r in rows if r["prototype"] == "L" and best_existing_letter(r) != "L")


def cells_literal_under_best_existing_and_refused_by_prototype(rows):
    return sum(1 for r in rows if best_existing_letter(r) == "L" and r["prototype"] == "R")


def cells_unsafe_under_best_existing_and_refused_by_prototype(rows):
    return sum(1 for r in rows if best_existing_letter(r) == "U" and r["prototype"] == "R")


def cells_stalled_under_best_existing_and_literal_under_prototype(rows, paste):
    return sum(1 for r in rows if r["paste"] == paste and best_existing_letter(r) == "S" and r["prototype"] == "L")


def cells_unsafe_under_best_existing_and_literal_under_prototype(rows):
    return sum(1 for r in rows if best_existing_letter(r) == "U" and r["prototype"] == "L")


def cells_literal_under_best_existing_and_unsafe_under_prototype(rows):
    return sum(1 for r in rows if best_existing_letter(r) == "L" and r["prototype"] == "U")


def cells_under_best_existing(rows, best_letter):
    return sum(1 for r in rows if best_existing_letter(r) == best_letter)


def cells_under_best_existing_and_prototype(rows, best_letter, prototype_letter):
    return sum(1 for r in rows if best_existing_letter(r) == best_letter and r["prototype"] == prototype_letter)


def held_cells_with_d1_rule(rule):
    """Held cells whose D1 prediction came from this source (the `rule` column of the frozen D1 table)."""
    return [r for r in d1_held if r["rule"] == rule]


def held_cells_with_d1_rule_and_prediction(rule):
    return [r for r in held_cells_with_d1_rule(rule) if r["D1"] != "X"]


def held_cells_with_d1_rule_predicted_right(rule):
    return [r for r in held_cells_with_d1_rule_and_prediction(rule) if r["D1"] == prototype_held_letter[(r["queue"], r["reader"], r["transition"], r["paste"])]]


def cells_accepted_by_prototype(rows):
    return [r for r in rows if r["prototype"] != "R"]


def cells_wrong_for(rows, prediction):
    """Cells whose prediction column (M, D1 or standin) names an outcome other than the prototype's."""
    return [r for r in rows if r[prediction] != r["prototype"]]


def cells_with_prediction(rows, prediction):
    return [r for r in rows if r[prediction] != "X"]


def rec(prop_name, case, carrier, system):
    rows = [r for r in records if r["property"] == prop_name and r["case"] == case and r["carrier"] == carrier and r["system"] == system]
    assert len(rows) == 1, (prop_name, case, carrier, system)
    return rows[0]


def coop(row_part, route, carrier):
    rows = [r for r in cooperation if r["part"] == row_part and r["route"] == route and r["carrier"] == carrier and r["trials"] == "26"]
    assert len(rows) == 1, (row_part, route, carrier)
    return rows[0]


# ---- derived values used by several claims

prototype_held_letter = {(r["queue"], r["reader"], r["transition"], r["paste"]): r["prototype"] for r in prototype_held}
assert len(d1_held) == len(prototype_held) == len(prototype_held_letter) and all((r["queue"], r["reader"], r["transition"], r["paste"]) in prototype_held_letter for r in d1_held)

# The held variant's table covers the same 5,130 cells; its first-prototype column must be the prototype table's.
assert [tuple(r[k] for k in ("queue", "reader", "transition", "paste")) for r in held_variant] == \
    [tuple(r[k] for k in ("queue", "reader", "transition", "paste")) for r in prototype_held]
assert all(a["first_prototype"] == b["prototype"] for a, b in zip(held_variant, prototype_held))


def held_variant_cells_measured():
    """Cells the held-variant campaign ran; the others carry the first prototype's outcome."""
    return [r for r in held_variant if r["cell_class"] != "carried"]


def held_variant_cells_of_class(cell_class):
    return [r for r in held_variant if r["cell_class"] == cell_class]


def held_variant_cells_measured_as_predicted():
    return [r for r in held_variant_cells_measured() if r["measured"] == r["D2"]]


def held_variant_cells_standin_measured_same_as_variant(rows):
    """Cells in which the stand-in sender's outcome, from the first experiment's table, equals the held variant's measured outcome."""
    standin = {(r["queue"], r["reader"], r["transition"], r["paste"]): r["standin"] for r in prototype_held}
    return [r for r in rows if standin[(r["queue"], r["reader"], r["transition"], r["paste"])] == r["measured"]]


def held_grid_cells_with_outcome(rows, column, letter):
    """Cells of a held-grid table whose outcome in the named column is this letter; `composite` is the held variant's."""
    return sum(1 for r in rows if r[column] == letter)


def held_grid_cells_literal_under_variant_and_not_under_best_existing(rows, existing_column):
    return [r for r in rows if r["composite"] == "L" and r[existing_column] not in ("L", "-")]


def held_grid_cells_literal_under_best_existing_and_not_under_variant(rows, existing_column):
    return [r for r in rows if r[existing_column] == "L" and r["composite"] != "L"]


def patch_lines_added_plus_removed(path):
    """Changed lines of a unified diff, counting only lines inside hunks, as the prototype README counts its 506."""
    total = 0
    left_old = left_new = 0
    for line in path.read_text(encoding="utf-8").splitlines():
        header = re.match(r"@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@", line)
        if header and not (left_old or left_new):
            left_old, left_new = (int(g) if g is not None else 1 for g in header.groups())
        elif left_old or left_new:
            if line.startswith("-"):
                total += 1
                left_old -= 1
            elif line.startswith("+"):
                total += 1
                left_new -= 1
            elif line.startswith("\\"):
                pass
            else:
                left_old -= 1
                left_new -= 1
    return total


def reach_frames_downstream_at_least(arm, size):
    """Reach-survey cells of one arm, a frame carrier (APC, OSC or DCS) sent into the application at this size or larger."""
    return [r for r in reach_observed if r["cell"] in reach_carriers and reach_carriers[r["cell"]]["arm"] == arm
            and reach_carriers[r["cell"]]["family"] == "frame-down" and int(reach_carriers[r["cell"]]["size"]) >= size]


full = level("full")
free ={q: {int(r["free_bytes"]) for r in level(q)} for q in PROTOTYPE_LEVELS.values()}
assert all(len(v) == 1 for v in free.values())
free = {q: next(iter(v)) for q, v in free.items()}
matrix_rows = [r for r in cells if r["experiment"] == "matrix" and r["system"] == "Linux 6.18"]
readers = len({r["reader"] for r in matrix_rows})
assert {int(r["n"]) for r in matrix_rows if r["sender"] == "plain"} == {60}  # 20 pastes, three repetitions
matrix_pastes = 60 // 3
PASTE_COUNT = len(PASTES)
assert all(len(r[k]) == PASTE_COUNT for r in held for k in ("best_existing", "kernel_insertion"))
assert all(len(prototype_level(q)) == len(full) * PASTE_COUNT for q in PROTOTYPE_LEVELS) and len(prototype_held) == 5 * len(full) * PASTE_COUNT
assert [r["paste"] for r in prototype_level("fill:4095")[:PASTE_COUNT]] == PROTOTYPE_PASTES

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
page_now = KERNEL_PAGE  # the page the claims below are about; set again where a section turns to another page


def require(ok, statement):
    """A statement the page makes in words, which the tables must support."""
    if not ok:
        UNSUPPORTED.append(statement)


def claim(name, phrase, *values):
    CLAIMS.append((page_now, name, phrase, list(values)))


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
prototype_ordinary_counts = Counter(r["prototype"] for r in prototype_ordinary)
claim("proposals: literal cells", "all {} reader and paste cells, {} of them literal", len(prototype_ordinary), prototype_ordinary_counts["L"])
claim("proposals: literal row over five levels", "Over five queue levels, {} of {} held cells literal that the best existing sender missed, for {} refused that it delivered literally",
      cells_literal_under_prototype_not_under_best_existing(prototype_held), len(prototype_held),
      cells_literal_under_best_existing_and_refused_by_prototype(prototype_held))
claim("proposals: held variant gains and losses", "Holding the paste until there is room instead: {} gained, {} lost, none refused (measured)",
      len(held_grid_cells_literal_under_variant_and_not_under_best_existing(held_variant, "existing_6_18")),
      len(held_grid_cells_literal_under_best_existing_and_not_under_variant(held_variant, "existing_6_18")))

# Foreground generation
per_cell = {int(r["runs"]) for r in endpoint}
assert len(per_cell) == 1
claim("cell count and runs", "Each of the {} cells ran {} times", len(endpoint), per_cell.copy().pop())
claim("controlled comparison", "the same {} histories, {} runs each", len(cells_of(private)), per_cell.copy().pop())
for label, path, validates in (("Private (one per program instance)", private, "yes"), ("Private", private_raw, "no"), ("Shared (one for the view)", shared, "yes"), ("Shared", shared_raw, "no")):
    claim(f"endpoint table: {label}, validates {validates}", row(label, validates, "{}/{}", "{}/{}", "{}/{}"),
          wrong_runs(path), runs(path), delivered_runs(path), runs(path), reclamation_histories(path), len(cells_of(path)))
private_other = [("no effect; reported expired", "expiry"), ("no effect; reported refused", "a changed interaction"), ("no effect; reported unknown", "an unknown outcome")]
private_not_delivered = runs(private) - delivered_runs(private)
require(wrong_runs(private) == 0 and sum(runs_of_path_ending_with_outcome(private, o) for o, _ in private_other) == private_not_delivered,
        "every private run with validation that did not deliver had no effect and a reported expiry, refusal or unknown outcome, and none had a wrong effect")
claim("private runs: delivered and not", "Of the {} private runs with validation, {} delivered the paste to its recipient. The other {} had no effect: {} reported expiry, {} refused a changed interaction and {} reported an unknown outcome",
      runs(private), delivered_runs(private), private_not_delivered, *[runs_of_path_ending_with_outcome(private, o) for o, _ in private_other])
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
claim("nine readers, pastes, cells, trials", "by {} pastes: {} cells, {} trials, and three more per cell",
      matrix_pastes, readers * matrix_pastes, int(sum(int(r["n"]) for r in cells if r["experiment"] == "matrix" and r["system"] == "Linux 6.18" and r["sender"] in ("plain", "vlnext", "extproc", "broker", "tiocsti"))))
assert readers == 9 and matrix_pastes == PASTE_COUNT + 1  # the extra matrix paste is the 5,000-byte line, which the held run leaves out
broker_counts, broker_rows = matrix("broker")
claim("plain write row", row("Plain write", *["{}"] * 6), *lit_row("plain", matrix("plain")[0]))
claim("refusal row", row("Refuse C0 controls except TAB and LF, and DEL", *["{}"] * 6), *lit_row("broker", broker_counts))
best = derived("best-existing")[0]
claim("best existing row", row("Best existing sender", *["{}"] * 6), *lit_row("best", best))
claim("prototype row", row("Prototype (measured)", *["{}"] * 6),
      *[cells_with_prototype(prototype_ordinary, letter) for letter in "LRAIUS"])
kernel = derived("kernel-literal")[0]
require(best == kernel, "the best existing sender and the model M agree in every matrix cell")
require({(r["reader"], r["paste"]): r["prototype"] for r in prototype_ordinary} == {(r["reader"], r["paste"]): r["M"] for r in prototype_ordinary},
        "the prototype's outcome equals M in every ordinary cell")
best_not_literal = {(r["reader"], p.split("=")[0]): p.split("=")[1] for r in cells
                    if r["experiment"] == "derived" and r["sender"] == "best-existing" and r["system"] == "Linux 6.18" and r["unit"] == "cells"
                    for p in r["not_literal_pastes"].split(" | ")[0].split() if p != "-"}
LETTER_OF = {"literal": "L", "refused": "R", "altered": "A", "interrupted": "I", "unsafe": "U", "stalled": "S"}
require({(r["reader"], r["paste"]): r["prototype"] for r in prototype_ordinary if r["prototype"] != "L"} == {k: LETTER_OF[v] for k, v in best_not_literal.items()},
        "the best existing sender's outcome equals the prototype's in every ordinary cell")
claim("refusal unsafe cells", "its {} unsafe cells are all LF", broker_counts["unsafe"])
require({(r["reader"], p.split("=")[0]) for r in broker_rows if int(r["unsafe"]) for p in r["not_literal_pastes"].split() if p.endswith("=unsafe")} == {
    (reader, "lf") for reader in ("bash-read", "bash-read-s", "zsh-read", "python-input", "python-readline")},
        "the refusal comparator's unsafe cells are all LF, in bash read, read -s, zsh read, Python input() and Python readline")
claim("insertion matches best existing", "matches the prototype in all {} cells, and only {} are literal under either", readers * matrix_pastes, best["literal"])
claim("other cells", "Of the other {}, {} are the reader's own interpretation", readers * matrix_pastes - best["literal"], readers * matrix_pastes - best["literal"] - best["refused"])
claim("refused cells", "and {} are refusals of lines over", best["refused"])

# Literal input: held delivery
claim("held pairs", "{} cells ({} reader and change pairs by {} pastes", len(full) * PASTE_COUNT, len(full), PASTE_COUNT)
conditions_per_reader = {reader: {r["change"] for r in full if r["reader"] == reader} for reader in {r["reader"] for r in full}}
assert {len(v) for v in conditions_per_reader.values()} == {6} and len({r["change"] for r in full}) == 7
claim("held conditions", f"The {{}} pairs are nine readers with {WORDS[6]} applicable conditions each: no change, plus {WORDS[5]} settings changes", len(full))
require(all("none" in v for v in conditions_per_reader.values()), "each reader has a no-change condition")
require({"icanon-off-to-on" in v for v in conditions_per_reader.values()} == {True, False} and all(("icanon-off-to-on" in v) != ("icanon-on-to-off" in v) for v in conditions_per_reader.values()),
        "each reader has one change of canonical mode, and its direction depends on the reader")
claim("prototype held cells", f"ran the same cells at {WORDS[len(PROTOTYPE_LEVELS)]} queue levels, {{}} in all", len(prototype_held))
require(all(re.fullmatch(r"[LRAIUS]3", r["prototype_reps"]) for r in prototype_held + prototype_ordinary), "each prototype cell's three trials gave one outcome")
claim("prototype table caption", "Each row counts {} cells", len(full) * PASTE_COUNT)
levels_in_table = (("0 (full)", "fill:4095", 0), ("2", "fill:4093", 2), ("5", "fill:4090", 5), ("5, begun line", "fill:4000+typed:90", 5), ("9", "fill:4086", 9))
for label, queue, free_bytes in levels_in_table:
    at = prototype_level(queue)
    require(free[PROTOTYPE_LEVELS[queue]] == free_bytes, f"queue level {queue} leaves {free_bytes} bytes free")
    claim(f"prototype table: {label} free", row(label, *["{}"] * 5),
          cells_with_prototype(at, "L"), cells_with_prototype(at, "R"), cells_with_prototype(at, "U"),
          cells_with_best_existing(at, "L"), cells_with_best_existing(at, "U"))
begun = prototype_level("fill:4000+typed:90")
at_five = prototype_level("fill:4090")
require(free["fill:4000+typed:90"] == 5 and [f(begun, k) for f in (cells_with_prototype, cells_with_best_existing) for k in "LRU"] ==
        [f(at_five, k) for f in (cells_with_prototype, cells_with_best_existing) for k in "LRU"],
        "a begun line at 5 free changes none of the table's counts")
at_full = prototype_level("fill:4095")

# Availability
refused_cells = [r for r in prototype_held if r["prototype"] == "R"]
require(all(r["M"] != "R" for r in refused_cells), "M predicted a reader outcome for every held cell the prototype refused")

# The prototype against the best existing sender, over all five levels
require(not any(r["prototype"] == "I" for r in prototype_held), "the prototype interrupted no held cell")
claim("prototype accounting: literal gained and refused", "The prototype was literal in {} cells where the best existing sender was not and refused {} where that sender was literal",
      cells_literal_under_prototype_not_under_best_existing(prototype_held), cells_literal_under_best_existing_and_refused_by_prototype(prototype_held))
claim("prototype accounting: unsafe", "Its reductions in unsafe outcomes came only from refusal: {} cells unsafe under the best existing sender were refused, and none became literal",
      cells_unsafe_under_best_existing_and_refused_by_prototype(prototype_held))
require(cells_unsafe_under_best_existing_and_literal_under_prototype(prototype_held) == 0, "no cell unsafe under the best existing sender became literal under the prototype")
require(cells_under_best_existing_and_prototype(prototype_held, "U", "U") + cells_unsafe_under_best_existing_and_refused_by_prototype(prototype_held) == cells_under_best_existing(prototype_held, "U"),
        "every cell the best existing sender left unsafe is unsafe or refused under the prototype")

# The held variant: its table must carry the existing senders' and the prototype's letters unchanged
require(all(r["existing_6_18"] == best_existing_letter(p) for r, p in zip(held_variant, prototype_held)), "the held variant's table carries the best existing sender's letters from the held table")
measured_variant = held_variant_cells_measured()
newly_admitted = held_variant_cells_of_class("newly-admitted")
split_controls = held_variant_cells_of_class("split-newline-control")
carried_cells = held_variant_cells_of_class("carried")
newly_admitted_keys = {(r["queue"], r["reader"], r["transition"], r["paste"]) for r in newly_admitted}
require(len(newly_admitted) + len(split_controls) + len(carried_cells) == len(held_variant)
        and newly_admitted_keys == {(r["queue"], r["reader"], r["transition"], r["paste"]) for r in prototype_held if r["prototype"] == "R"},
        "the newly admitted cells are exactly the held cells the prototype refused")
require(all(r["measured_reps"][1:] == "3" and r["measured_reps"][0] == r["measured"] for r in measured_variant), "each measured held-variant cell gave one outcome in all three trials")
require(all(r["composite"] == (r["measured"] if r["cell_class"] != "carried" else r["first_prototype"]) for r in held_variant), "the held variant's whole-grid outcome is the measured one, or the prototype's for carried cells")
require(not any(r["composite"] in ("R", "I") for r in held_variant), "the held variant refused and interrupted no held cell")
claim("held variant: size", "It is {} changed lines on top of the prototype's {}", patch_lines_added_plus_removed(LITERAL_PROTOTYPE / "literal-input-held.patch"), patch_lines_added_plus_removed(LITERAL_PROTOTYPE / "literal-input.patch"))
claim("held variant: predicted outcomes", "right in all {} cells measured (the {} the prototype refused and {} split-newline controls)",
      len(held_variant_cells_measured_as_predicted()), len(newly_admitted), len(split_controls))
require(len(held_variant_cells_measured_as_predicted()) == len(measured_variant), "the held variant's measured outcome equals its prediction in every measured cell")
claim("held variant: stand-in", "was right in all {} of the first kind", len(held_variant_cells_standin_measured_same_as_variant(newly_admitted)))
require(len(held_variant_cells_standin_measured_same_as_variant(newly_admitted)) == len(newly_admitted), "the stand-in's outcome equals the held variant's in every newly admitted cell")
claim("held variant: carried cells", "The other {} cells are the prototype's, not rerun", len(carried_cells))
for label, letter in (("Literal", "L"), ("Altered", "A"), ("Interrupted", "I"), ("Stalled", "S"), ("Unsafe", "U")):
    under_best = [r for r in held_variant if r["existing_6_18"] == letter]
    claim(f"held variant paired table: best existing sender {label.lower()}", row(label, "{}", *["{}"] * 4),
          len(under_best), *[held_grid_cells_with_outcome(under_best, "composite", v) for v in "LASU"])
claim("held variant paired table: all cells", row("All cells", "{}", *["{}"] * 4),
      len(held_variant), *[held_grid_cells_with_outcome(held_variant, "composite", v) for v in "LASU"])
claim("held variant: literal, refused", "The variant refuses none, against the prototype's {}, and is literal in {} cells against {} and the existing sender's {}",
      held_grid_cells_with_outcome(held_variant, "first_prototype", "R"), held_grid_cells_with_outcome(held_variant, "composite", "L"),
      held_grid_cells_with_outcome(held_variant, "first_prototype", "L"), held_grid_cells_with_outcome(held_variant, "existing_6_18", "L"))
variant_losses = held_grid_cells_literal_under_best_existing_and_not_under_variant(held_variant, "existing_6_18")
same_version = [r for r in held_variant if r["existing_7_4"] != "-"]
claim("held variant: gains and losses", "It gains {} literal cells and loses {} (same-version subset: {} and {}); unsafe cells fall from {} to {} (prototype {})",
      len(held_grid_cells_literal_under_variant_and_not_under_best_existing(held_variant, "existing_6_18")), len(variant_losses),
      len(held_grid_cells_literal_under_variant_and_not_under_best_existing(same_version, "existing_7_4")),
      len(held_grid_cells_literal_under_best_existing_and_not_under_variant(same_version, "existing_7_4")),
      held_grid_cells_with_outcome(held_variant, "existing_6_18", "U"), held_grid_cells_with_outcome(held_variant, "composite", "U"), held_grid_cells_with_outcome(held_variant, "first_prototype", "U"))
variant_losses_to_unsafe = [r for r in variant_losses if r["composite"] == "U"]
claim("held variant: loss kinds", "{} become altered and {} unsafe (LF, CR and", len([r for r in variant_losses if r["composite"] == "A"]), len(variant_losses_to_unsafe))
require(all(r["reader"] == "python-readline" and r["transition"] == "icanon-off" for r in variant_losses), "every literal cell the held variant lost is Python readline with canonical mode turned off")
require({r["paste"] for r in variant_losses_to_unsafe} == {"lf", "cr", "ctrl-o"} and {r["queue"] for r in variant_losses} == {"fill:4095", "fill:4093"},
        "the losses to unsafe are LF, CR and ^O, at the full queue and 2 bytes free, where the best existing sender was literal")
claim("held variant: regressions", f"at the cost of {WORDS[len(variant_losses_to_unsafe)]} Python readline regressions")
open_population_retirements = sum(1 for r in retirement if r["open_population"].startswith("retires"))
claim("held variant: open population", "retirement in an open population (still about {})", open_population_retirements)

# The reach test's result (What comes next)
reach_by_cell = {r["cell"]: r for r in reach_observed}
frames_into_console_host = {size: {reach_by_cell[c]["observed"] for c in reach_by_cell if c in reach_carriers and reach_carriers[c]["arm"] == "D"
                                  and reach_carriers[c]["family"] == "frame-down" and reach_carriers[c]["size"] == str(size)} for size in (64, 4096, 65536)}
require(frames_into_console_host == {64: {"intact"}, 4096: {"altered"}, 65536: {"altered"}},
        "through WezTerm's console host a frame into the application is intact at 64 bytes and altered at 4,096 and 65,536")
require({r["observed"] for r in reach_frames_downstream_at_least("M", 0)} == {"intact"} and len(reach_frames_downstream_at_least("M", 0)) == 9,
        "through a mux domain in WSL every frame into the application is intact at every size")
histories_direct_and_mux = [r for r in reach_observed if re.fullmatch(r"H\d\d-[DM]", r["cell"])]
require(len(histories_direct_and_mux) == 28 and all(r["verdict"] == "matches" or r["verdict"].startswith("gate unavailable") for r in histories_direct_and_mux),
        "every operation history ran directly into WSL and through the mux domain and matched its prediction, or had its Enter gate unavailable to the judge")
pane_switch_trials = [reach_by_cell[c]["observed"] for c in ("Z15-Z", "Z16-Z")]
require(all(re.fullmatch(r"(correct (refusal|delivery) \d+(, )?)+", t) for t in pane_switch_trials) and not any("wrong" in t for t in pane_switch_trials),
        "after an immediate pane switch inside Zellij every trial was a correct delivery or a correct refusal, none to the wrong pane")
reach_amendment_by_cell = {r["cell"]: r for r in table("reach/observed-amendment-1")}


def pastes_after_pane_switch(observed_by_cell):
    """Trials of the two immediate pane-switch cells inside Zellij (Z15-Z, Z16-Z): (refused, total)."""
    counts = [dict((kind, int(n)) for kind, n in re.findall(r"correct (refusal|delivery) (\d+)", observed_by_cell[c]["observed"])) for c in ("Z15-Z", "Z16-Z")]
    return sum(c.get("refusal", 0) for c in counts), sum(sum(c.values()) for c in counts)


stock_refused, stock_switch_trials = pastes_after_pane_switch(reach_amendment_by_cell)
fork_refused, fork_switch_trials = pastes_after_pane_switch(reach_by_cell)
require(fork_switch_trials == stock_switch_trials and not any("wrong" in reach_amendment_by_cell[c]["observed"] for c in ("Z15-Z", "Z16-Z")),
        "official Zellij ran as many immediate pane-switch trials as the fork, none delivered to the wrong pane")
claim("stock Zellij: refusals after a pane switch", "refused more of the pastes made right after a pane switch: {} of {} against {}",
      stock_refused, stock_switch_trials, fork_refused)
owner_run_cells = [reach_amendment_by_cell[f"{c}-{arm}"] for arm in "DZ" for c in ("MH", "MM", "MP")]
owner_run_passed, owner_run_valid = (sum(int(re.match(r"(\d+) of (\d+) valid", r["observed"]).group(g)) for r in owner_run_cells) for g in (1, 2))
require(all(r["verdict"] == "matches" and not r["stops"] for r in owner_run_cells),
        "every cell of the owner run with physical keys matched its prediction, with no stop condition")
claim("owner run with physical keys", "every Enter then waited for its paste, in {} of {} tries", owner_run_passed, owner_run_valid)
owner_units = [reach_by_cell[f"U{k:02d}"] for k in range(1, 18)]
require(all(r["verdict"] != "not run" for r in owner_units) and not any("wrong" in r["observed"] for r in owner_units),
        "the owner's physical-key units ran, and none delivered to the wrong pane")

# Interpretation
accepted_cells = cells_accepted_by_prototype(prototype_held + prototype_ordinary)
accepted_held_cells = cells_accepted_by_prototype(prototype_held)
m_wrong = cells_wrong_for(accepted_cells, "M")
split_newline = [r for r in prototype_held if r["class_M"] == "underspecified"]
accepted_ordinary_cells = cells_accepted_by_prototype(prototype_ordinary)
claim("M wrong cells", "Of the {} accepted cells (ordinary and held pooled: {} + {}), the pre-build prediction named the wrong reader outcome in {}",
      len(accepted_cells), len(accepted_held_cells), len(accepted_ordinary_cells), len(m_wrong))
require(len(m_wrong) == sum(1 for r in m_wrong if r["paste"] == "ctrl-s") + len(split_newline) and all(r["M"] == "S" and r["prototype"] == "L" for r in m_wrong if r["paste"] == "ctrl-s"),
        "M's wrong cells are the pasted ^S cells, where M said stall and the prototype was literal, and the split-newline cells")
d1_determined = cells_with_prediction(accepted_cells, "D1")
d1_abstained_cells = [r for r in prototype_held + prototype_ordinary if r["D1"] == "X"]
d1_abstained_reasons = [r["x_reason"] for r in d1_held if r["D1"] == "X"]
require(len(d1_abstained_cells) == len(d1_abstained_reasons) and {id(r) for r in d1_abstained_cells} <= {id(r) for r in accepted_held_cells} and all(re.match(r"ICANON off to on with \d+ of \d+ bytes processed before the change$", x) for x in d1_abstained_reasons)
,
        "every cell where D1 abstained is a held cell the prototype accepted, where canonical mode switched from off to on after part of the paste was processed")
claim("D1 wrong cells", "(D1) was wrong in {} of {} where it predicts ({} held + {} ordinary) and abstained in {} held cells",
      len(cells_wrong_for(d1_determined, "D1")), len(d1_determined), len(cells_with_prediction(accepted_held_cells, "D1")), len(cells_with_prediction(accepted_ordinary_cells, "D1")), len(d1_abstained_cells))
stand_in_wrong = cells_wrong_for(accepted_held_cells, "standin")
require(stand_in_wrong == [r for r in prototype_held if r["class_standin"] == "stand-in"] and stand_in_wrong == split_newline,
        "the stand-in's wrong cells are the split-newline cells")
require(all(r["class_standin"] == "" for r in prototype_ordinary), "no ordinary cell differs for the stand-in")

claim("split newline cells", "In {} cells a pasted newline is split", len(split_newline))

# Python readline
readline_cells = [r for r in prototype_held if r["reader"] == "python-readline" and r["transition"] == "icanon-off" and r["paste"] in ("lf", "cr", "ctrl-o")]
require(len(readline_cells) == 15 and all(r["M"] == "U" for r in readline_cells),
        "M said unsafe for Python readline's LF, CR and ^O after leaving canonical mode at every queue level")
require(all(r["prototype"] in "RU" for r in readline_cells) and all(r["prototype"] == "U" for r in readline_cells if r["queue"] in ("fill:4090", "fill:4086", "fill:4000+typed:90") and r["paste"] != "lf"),
        "Python readline's LF, CR and ^O after leaving canonical mode were unsafe wherever the prototype accepted them")
require({r["reader"] for r in at_full if r["prototype"] == "U"} == {"python-readline", "zsh-read"},
        "the prototype's unsafe cells at the full queue are Python readline and zsh read")

# Split newline
require({(r["reader"], r["queue"], r["prototype"], r["M"], r["standin"]) for r in split_newline} ==
        {(reader, queue, "U", "A", "A") for reader in ("bash-read", "bash-read-s", "python-input") for queue in ("fill:4090", "fill:4000+typed:90")},
        "the six split-newline cells are bash read, read -s and Python input() at 5 free: unsafe under the prototype, altered under M and the stand-in")

# D1 by the source of each prediction (the page links the results README for the detail)
require(all(len(held_cells_with_d1_rule_predicted_right(rule)) == len(held_cells_with_d1_rule_and_prediction(rule)) for rule in ("copy M", "refusal", "s-bypass")),
        "D1 was right in every held cell where it predicted, from each source")
require(all(r["D1"] == "X" for r in held_cells_with_d1_rule("undetermined")) and all(r["D1"] != "X" for rule in ("copy M", "refusal", "s-bypass") for r in held_cells_with_d1_rule(rule)),
        "D1 makes no prediction in exactly the undetermined cells")
require({r["rule"] for r in d1_held} == {"copy M", "refusal", "s-bypass", "undetermined"}, "D1's sources are copied M, the admission rule, the flow-control bypass and abstention")

# Admission rule
require(all((r["D1"] == "R") == (r["prototype"] == "R") for r in prototype_held + prototype_ordinary), "D1 says refused exactly where the prototype refused")

# ^S
ctrl_s_accepted = [r for r in cells_accepted_by_prototype(prototype_held) if r["paste"] == "ctrl-s" and r["M"] == "S"]
require(all(r["prototype"] == "L" for r in ctrl_s_accepted), "every accepted held pasted ^S that M called a stall arrived literally")

# The contracts table
claim("contract: safe, unsafe cells", "the held variant leaves {} unsafe cells of {} (best existing sender {})",
      held_grid_cells_with_outcome(held_variant, "composite", "U"), len(held_variant), held_grid_cells_with_outcome(held_variant, "existing_6_18", "U"))
unsafe_under_variant = [r for r in held_variant if r["composite"] == "U"]
require({r["reader"] for r in unsafe_under_variant if r["cell_class"] != "split-newline-control"} == {"python-readline", "zsh-read"} and len(split_controls) == 6 and all(r["composite"] == "U" for r in split_controls),
        "the held variant's unsafe cells are Python readline and zsh read, plus the six split-newline cells")
claim("contract: safe", "left {} unsafe cells", broker_counts["unsafe"])
variant_at_full = [r for r in held_variant if r["queue"] == "fill:4095"]
claim("contract: faithful", "the held variant is literal in {} of {} cells; the rest are the reader's own interpretation",
      held_grid_cells_with_outcome(variant_at_full, "composite", "L"), len(variant_at_full))
require({r["composite"] for r in variant_at_full if r["composite"] != "L"} <= set("AUS"), "at the full queue the held variant's cells that are not literal are altered, unsafe or stalled")
refused_pastes = sum(1 for p in PASTES if p not in PASSES_REFUSAL)
claim("contract: available, prototype", "the prototype's immediate refusal ({} of {} cells; {} of {} over five levels); met by the held variant, which refused none", cells_with_prototype(at_full, "R"), len(at_full), len(refused_cells), len(prototype_held))
claim("contract: available", "refuses {} of {} matrix cells and {} of {} held", broker_counts["refused"], readers * matrix_pastes, refused_pastes * len(full), len(full) * PASTE_COUNT)
claim("contract: literal", "arrived literally in all {} accepted cells (the pre-build prediction said stall)", len(ctrl_s_accepted))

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
require(len(retires) == 1, "exactly one row retires on a closed Linux stack")
require(all("terminals" in r["adopters_needed"] for r in gated + retires) and not any("multiplexer" in r["adopters_needed"] or "shell" in r["adopters_needed"] for r in retirement),
        "literal insertion's rows need terminals as well as the kernel, and none needs multiplexers or shells")
retired_lines = int(retires[0]["lines"])
disappearing_rows, disappearing_lines = disposition["disappears"]
claim("retirement comparison: literal insertion", row("Literal insertion", "0 of {} mechanisms (the {} rows are gated, not deleted)", "{} of {} mechanisms ({}%), {} of {} lines ({}% of lines)"),
      total_rows, len(gated), len(retires), total_rows, round(100 * len(retires) / total_rows, 1), retired_lines, total_lines, round(100 * retired_lines / total_lines, 1))
claim("retirement comparison: operation path", row("Operation path (reference design)", "Legacy machinery stays while unchanged programs exist (deduced, not counted)",
      "{} of {} mechanisms ({}%), {} of {} lines ({}%), estimated unnecessary under full adoption"),
      disappearing_rows, total_rows, round(100 * disappearing_rows / total_rows), disappearing_lines, total_lines, round(100 * disappearing_lines / total_lines))
require("VINTR" in retires[0]["reason"] and retires[0]["component"] == "xterm", "the one retiring row is xterm's control set")
claim("row calls", "{} are read from source, {} measured, {} deduced and {} open", basis["source"], basis["measured"], basis["deduction"], basis["open"])


# The case study (docs/predicting-an-interface-before-it-exists.md)
page_now = CASE_PAGE
claim("case: cells", "there are {}, {} in the ordinary matrix and {} in the held matrix", len(prototype_ordinary) + len(prototype_held), len(prototype_ordinary), len(prototype_held))
claim("case: readers and pastes", "Nine real readers, {} synthetic pastes in the ordinary matrix and {} in the held one", matrix_pastes, PASTE_COUNT)
require(readers == 9, "the matrix has nine readers")
claim("case: opening", "named the wrong outcome in {} of {} accepted cells, but the interface refused {} of {} held-delivery cells the model",
      len(m_wrong), len(accepted_cells), len(refused_cells), len(prototype_held))
claim("case: M wrong", "named the wrong reader outcome in {} of {} cells: {} pasted", len(m_wrong), len(accepted_cells), sum(1 for r in m_wrong if r["paste"] == "ctrl-s"))
claim("case: M wrong split newlines", "and {} split newlines", len(split_newline))
claim("case: refusals", "The facility refused {} of {} held cells, and M had predicted a reader outcome for every one", len(refused_cells), len(prototype_held))
claim("case: D1 wrong", "It was wrong in {} of {} accepted cells where it predicted, and it made no prediction in {}",
      len(cells_wrong_for(d1_determined, "D1")), len(d1_determined), len(accepted_cells) - len(d1_determined))
claim("case: stand-in wrong", "It was wrong in {} of {} accepted held cells, all among the cases D1 left open", len(stand_in_wrong), len(accepted_held_cells))
require(len(split_newline) == 6, "the split-newline cells are six")
claim("case: paired accounting", "the facility was literal in {} cells where that sender was not and refused {} where it had been literal. "
      "Of the cells that were unsafe under the existing sender, {} became refusals, none became literal, and none that were literal became unsafe",
      cells_literal_under_prototype_not_under_best_existing(prototype_held), cells_literal_under_best_existing_and_refused_by_prototype(prototype_held),
      cells_unsafe_under_best_existing_and_refused_by_prototype(prototype_held))
require(cells_unsafe_under_best_existing_and_literal_under_prototype(prototype_held) == 0 and cells_literal_under_best_existing_and_unsafe_under_prototype(prototype_held) == 0,
        "no cell unsafe under the best existing sender became literal, and none literal became unsafe")
all_cells = prototype_held + prototype_ordinary
require({r["class_M"] for r in all_cells} <= {"", "predicted-by-D1", "underspecified"} and {r["class_standin"] for r in all_cells} <= {"", "stand-in"}
        and [r for r in prototype_held if r["class_M"] == "underspecified"] == [r for r in prototype_held if r["class_standin"] == "stand-in"],
        "no cell falls in the classes 'build misses the contract' or 'measurement does not establish it'; six fall in 'contract underspecified' and the same six in 'stand-in changed a condition'")
d1_abstained = [r for r in all_cells if r["D1"] == "X"]
claim("case: abstentions", "Of the {} cells where D1 abstained, M and the stand-in were each right in {}", len(d1_abstained), sum(1 for r in d1_abstained if r["M"] == r["prototype"]))
require(sum(1 for r in d1_abstained if r["M"] == r["prototype"]) == sum(1 for r in d1_abstained if r["standin"] == r["prototype"]), "M and the stand-in were right in the same number of the cells where D1 abstained")
require(len(cells_wrong_for(d1_determined, "D1")) == 0, "D1 was right in every cell where it predicted")
claim("case: coverage", "D1 was right in all {} cells where it predicted, but among the held cells {} of its {} predictions copied M",
      len(cells_with_prediction(all_cells, "D1")), len(held_cells_with_d1_rule_and_prediction("copy M")), len(cells_with_prediction(d1_held, "D1")))
claim("case: source", "{} of {} refusals derived from the admission rule and {} of {} flow-control bypasses",
      *[n for rule in ("refusal", "s-bypass") for n in (len(held_cells_with_d1_rule_predicted_right(rule)), len(held_cells_with_d1_rule_and_prediction(rule)))])

claim("case: second experiment, opening", "A second experiment that modelled admission explicitly was right in all {} cells it measured", len(held_variant_cells_measured_as_predicted()))
claim("case: second experiment, predicted", "They were right in all {} cells measured. The stand-in also predicted all {} cells the first prototype refused",
      len(held_variant_cells_measured_as_predicted()), len(held_variant_cells_standin_measured_same_as_variant(newly_admitted)))
claim("case: second experiment, split-newline controls", f"it still differs in the {WORDS[len(split_controls)]} split-newline controls")
standin_letter = {(r["queue"], r["reader"], r["transition"], r["paste"]): r["standin"] for r in prototype_held}
require(all(standin_letter[(c["queue"], c["reader"], c["transition"], c["paste"])] != c["measured"] for c in split_controls),
        "the stand-in differs from the held variant's measured outcome in each split-newline control")
claim("case: second experiment, grid", f"the variant refused none and was literal in {{}} cells, against the existing sender's {{}}; it lost {{}} cells the existing sender delivered literally, {WORDS[len(variant_losses_to_unsafe)]} of them to unsafe",
      held_grid_cells_with_outcome(held_variant, "composite", "L"), held_grid_cells_with_outcome(held_variant, "existing_6_18", "L"), len(variant_losses))

# The prototype README's same-version comparison: only complete queue levels with an existing sender on the prototype kernel.
PROTOTYPE_PAGE = TABLES / "prototype/README.md"
page_now = PROTOTYPE_PAGE
matched_levels = {"full", "fill:4090", "fill:4000+typed:90"}
baseline_rows = [r for r in held_systems if r["system"] == "Linux 7.4-rc7" and r["queue"] in PROTOTYPE_LEVELS.values()]
baseline = {(r["queue"], r["reader"], r["change"]): r["best_existing"] for r in baseline_rows}
require(len(baseline) == len(baseline_rows) and {k[0] for k in baseline} == matched_levels,
        "Linux 7.4-rc7 has unique rows for exactly the three stated queue levels")
paired = Counter()
differences = []
seen = set()
for r in prototype_held:
    key = held_key(r)
    if key[0] not in matched_levels:
        continue
    cell = key, r["paste"]
    require(cell not in seen and key in baseline, "each same-version prototype cell has a unique baseline match")
    seen.add(cell)
    previous = best_existing_letter(r)
    existing = baseline[key][PROTOTYPE_PASTES.index(r["paste"])]
    paired[existing, r["prototype"]] += 1
    if existing != previous:
        differences.append((previous, existing, r["prototype"]))
require(len(seen) == len(baseline) * len(PROTOTYPE_PASTES), "all same-version baseline cells were matched")
require(differences == [("U", "I", "R")], "the only baseline change was unsafe to interrupted on a refused paste")
claim("same-version agreement", "baselines agree in {} of {} matched cells",
      paired.total() - len(differences), paired.total())
claim("same-version fidelity", "the prototype gained {} literal deliveries and refused {} previously literal pastes",
      sum(n for (before, after), n in paired.items() if before != "L" and after == "L"), paired["L", "R"])
claim("same-version safety", "Of {} unsafe outcomes, {} became refusals and {} remained unsafe",
      sum(n for (before, _), n in paired.items() if before == "U"), paired["U", "R"], paired["U", "U"])
require(all(after in ("U", "R") for before, after in paired if before == "U")
        and not paired["L", "U"], "only refusals removed unsafe outcomes and no literal paste became unsafe")

# The README's kernel paragraph
page_now = README
claim("readme: findings", "{} findings so far", len(findings))
claim("readme: retirement", "Of {} existing workarounds in terminals, multiplexers, shells, line editors and OpenSSH, {} would be unnecessary",
      total_rows, disposition["disappears"][0])

# ---- declared exceptions: numbers the tables cannot support, with the reason

EXCEPTIONS = [
    ("17,442", "trial count from raw rows kept outside git"),
    ("44 of 120", "trial count from raw rows kept outside git"),
    ("9 of 9 trials", "the supplementary arm (3 cells, 3 trials each) is in the results README, not in a table"),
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
    ("the first 256 bytes of any input frame longer than 256 bytes", "the console host's limit, found by the reach test's size probe in its README, not a table row"),
    ("0.46.0 plus 279 commits, 78f82c29", "the Zellij build the reach test ran on, from its README, not a table"),
    ("WezTerm 20240203", "the WezTerm release the reach test ran, a version from its README, not a count"),
    ("Zellij 0.46.0", "tool version"),
    ("An empty record reads as 0, the same as end of input", "the read() return value, from the table's extent rows"),
]


CASE_EXCEPTIONS = [
    ("92 probes pass", "probe count from the prototype README, not a table"),
    ("31,329 trials", "trial count from raw rows kept outside git"),
    ("4,095", "Linux canonical line limit, a kernel constant"),
    ("at most 17 bytes and one of 5,000", "paste lengths, from the results README"),
    ("100 ms", "the detector's threshold, from the analysis script"),
]

README_EXCEPTIONS = []


def fill(phrase, values):
    for value in values:
        phrase = phrase.replace("{}", f"{value:,}" if isinstance(value, int) else f"{value:g}", 1)
    return phrase


def mask(text):
    """Blank code spans and link targets, keeping every offset."""
    def blank(match):
        return re.sub(r"[^\n]", " ", match.group(0))
    text = re.sub(r"`[^`\n]*`", blank, text)
    text = re.sub(r"\]\([^)\n]*\)", blank, text)
    return re.sub(r"(?m)^\s*\d+\.(?=\s)", blank, text)


def check(page, exceptions, sweep, *, source=None, claims=None):
    """Problems on one page: claims that differ, exceptions that went stale and, if sweep, unchecked numbers."""
    name = page.relative_to(ROOT)
    if source is None:
        source = page.read_text(encoding="utf-8")
    text = mask(source)
    covered = [False] * len(text)
    problems = []

    def line_of(index):
        return text.count("\n", 0, index) + 1

    if claims is None:
        claims = [(n, phrase, values) for p, n, phrase, values in CLAIMS if p == page]
    for claim_name, phrase, values in claims:
        parts = phrase.split("{}")
        if len(parts) - 1 != len(values):
            problems.append(f"{name}: claim '{claim_name}': {len(parts) - 1} slots but {len(values)} values (a mistake in this script)")
            continue
        pattern = SLOT.join(re.escape(part) for part in parts)
        matches = list(re.finditer(pattern, text))
        if not matches:
            expected = fill(phrase, values)
            problems.append(f"{name}: claim '{claim_name}': the page has no phrase of the form \"{phrase}\"; the tables give \"{expected}\"")
            continue
        for match in matches:
            for index in range(match.start(), match.end()):
                covered[index] = True
            if values:
                found = [float(g.replace(",", "")) for g in match.groups()]
                if found != [float(v) for v in values]:
                    problems.append(f"{name}: claim '{claim_name}', line {line_of(match.start())}: the page says \"{match.group(0)}\", "
                                    f"the tables give \"{fill(phrase, values)}\"")

    for phrase, reason in exceptions:
        matches = list(re.finditer(re.escape(phrase), text))
        if not matches:
            problems.append(f"{name}: exception \"{phrase}\" ({reason}) is no longer on the page; remove it")
        for match in matches:
            for index in range(match.start(), match.end()):
                covered[index] = True

    if sweep:
        for match in NUMBER.finditer(text):
            if not all(covered[match.start():match.end()]):
                start = text.rfind("\n", 0, match.start()) + 1
                context = text[max(start, match.start() - 40):match.end() + 30].replace("\n", " ")
                problems.append(f"{name}: line {line_of(match.start())}: number {match.group(0)!r} is neither checked nor a declared exception: ...{context.strip()}...")
    return problems, len(claims), len(exceptions)


def evaluate(unsupported=None):
    problems = []
    summary = []
    for page, exceptions, sweep in ((KERNEL_PAGE, EXCEPTIONS, True), (CASE_PAGE, CASE_EXCEPTIONS, True), (README, README_EXCEPTIONS, False),
                                    (PROTOTYPE_PAGE, [], False)):
        found, claims, declared = check(page, exceptions, sweep)
        problems += found
        summary.append(f"{page.relative_to(ROOT)}: {claims} claims and {declared} declared exceptions")
    items = UNSUPPORTED if unsupported is None else unsupported
    problems += [f"the tables do not support: {statement}" for statement in items]
    return problems, summary


def self_test():
    def require_problem(problems, needle, case):
        if not any(needle in p for p in problems):
            raise SystemExit(f"self-test: {case}: expected problem containing {needle!r}, got {problems!r}")

    source = KERNEL_PAGE.read_text(encoding="utf-8")
    masked = mask(source)
    target = next((n, phrase, values) for p, n, phrase, values in CLAIMS if p == KERNEL_PAGE and values)
    _, phrase, values = target
    pattern = SLOT.join(re.escape(part) for part in phrase.split("{}"))
    match = re.search(pattern, masked)
    assert match is not None, f"self-test: could not locate claim {target[0]!r}"
    span_text = source[match.start():match.end()]
    digit_match = re.search(r"\d+", span_text)
    assert digit_match is not None, f"self-test: no digit in {span_text!r}"
    wrong_num = str(int(digit_match.group(0)) + 1)
    mutated_span = span_text[:digit_match.start()] + wrong_num + span_text[digit_match.end():]
    mutated = source[:match.start()] + mutated_span + source[match.end():]
    problems, _, _ = check(KERNEL_PAGE, EXCEPTIONS, True, source=mutated)
    require_problem(problems, "the page says", "wrong number in claim")
    require_problem(problems, "the tables give", "wrong number gives table value")

    removed = source[:match.start()] + source[match.end():]
    problems, _, _ = check(KERNEL_PAGE, EXCEPTIONS, True, source=removed)
    require_problem(problems, "has no phrase of the form", "missing claim phrase")

    stray = source + "\nThere were 987654 stray trials.\n"
    problems, _, _ = check(KERNEL_PAGE, EXCEPTIONS, True, source=stray)
    require_problem(problems, "neither checked nor a declared exception", "uncovered stray number")

    problems, _, _ = check(KERNEL_PAGE, [("999999 nonexistent phrase", "test"), *EXCEPTIONS], True, source=source)
    require_problem(problems, "is no longer on the page", "stale exception")

    problems, _ = evaluate(unsupported=["synthetic unsupported statement"])
    require_problem(problems, "the tables do not support: synthetic unsupported statement", "unsupported invariant")

    print("check-kernel-page.py self-test passed.")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return 0
    if sys.argv[1:]:
        print(__doc__, file=sys.stderr)
        return 2
    problems, summary = evaluate()
    for problem in problems:
        print(problem)
    if problems:
        print(f"{len(problems)} problem(s)")
        return 1
    print("; ".join(summary) + " hold.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
