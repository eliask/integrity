"""Build the record comparison table from the guests' output.

    uv run --offline --no-project python -I record_compare.py RC_DIR OUT.tsv

RC_DIR holds records-linux618/ and records-openbsd77/, as run-guest.sh records writes them. Each
cell line becomes one row; the successor histories are judged by observe.py, the same judge the
other histories use. The rows that no program can measure (kernel copies, deployment) are written
here with their class and the source line that establishes them.
"""

import csv
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from observe import judge_events  # noqa: E402

COLUMNS = ("property", "case", "adapter", "os", "result", "n", "class", "kind", "evidence")
GUESTS = (("linux618", "Linux 6.18"), ("openbsd77", "OpenBSD 7.7"))
LEGEND = "n/F: n bytes, buffer full, end unknown; n/T: record longer than buffer, excess lost; 0/Z: zero bytes, empty record or end; 0/E: end of input; none: nothing arrived"


def flag(value):
    return "true" if value else "false"


def cell_rows(rec, evidence):
    """The rows one measurement line stands for: (property, case, result, n, kind)."""
    c = rec["cell"]
    if c == "empty":
        got = rec["recv_empty"]
        if got == "none":
            what = "an empty record never arrives (the send returned 0)"
        else:
            what = f"an empty record reads {got}; after the sender closed the reader reads {rec['recv_after_sender_close']}; the two {'differ' if rec['empty_differs_from_end'] else 'are the same observation'}"
        return [("extent", "empty record against end of input", what, "", "capability")]
    if c == "repeated":
        return [("extent", "five identical records, blocked writer", f"{rec['records_read']} records read, each one byte: {flag(rec['each_one_byte'])}",
                 f"{rec['records_read']}/5", "capability")]
    if c == "short":
        return [("extent", "100-byte record into a 40-byte buffer; 16-byte record into a 16-byte buffer",
                 f"short buffer reads [{rec['short_buffer_reads']}]; exact-length reads [{rec['exact_length_reads']}]", "", "capability")]
    if c == "oversize":
        return [("publication", "one 20000-byte record in one attempt", f"send returned {rec['send_20000']}; reader gets [{rec['reader_gets']}]", "", "capability")]
    if c == "maxsize":
        if "largest_accepted" in rec:
            what = f"largest record accepted whole: {rec['largest_accepted']} bytes; one byte more: {rec['next_larger']}"
        else:
            what = f"a 4 MiB attempt returned {rec['attempt_4MiB']} ({rec['note']})"
        return [("publication", "largest record one attempt takes", what, "", "capability")]
    if c in ("fault-small", "fault-large"):
        good = not rec["next_send"].startswith("-1")
        wedged = good and rec["then_reader_gets"] == "none"
        what = (f"send returned {rec['send']}; reader gets [{rec['reader_gets']}]; then a good 4-byte record: send {rec['next_send']}, reader gets [{rec['then_reader_gets']}]"
                + ("; later records never arrive (the stream holds a partial record)" if wedged else ""))
        label = (f"source faults after {rec['readable_bytes']} of {rec['total']} bytes")
        return [("publication", label, what, "", "capability")]
    if c == "cold-page":
        if "status" in rec:
            return []
        return [("publication", "source page read from disk during the copy, reader polling", f"{rec['split_into_records']} split, {rec['one_record_of_300']} intact, {rec['other']} other; first split [{rec['first_split']}]",
                 f"{rec['split_into_records']}/{rec['trials']}", "capability")]
    if c == "backpressure":
        what = (f"outstanding 1-byte records {rec['outstanding_1byte']}, 1000-byte records {rec['outstanding_1000byte']}; "
                f"sender torn at the limit: {flag(rec['torn_at_limit_1byte'] or rec['torn_at_limit_1000byte'])}; writable when full {flag(rec['writable_when_full'])}, after one read {flag(rec['writable_after_one_read'])}")
        return [("backpressure", "records a nonblocking sender can have outstanding", what, "", "capability")]
    if c == "teardown-reader":
        what = (f"after the reader closed with a record unread: next send {rec['send_after_reader_closed']}; sender poll [{rec['sender_poll'].strip()}]; "
                f"sender can see unread data: {rec['unread_bytes_seen_by_sender']}")
        return [("retention", "reader closes with a record queued", what, "", "capability")]
    if c in ("teardown-sender", "teardown-sender-settled"):
        when = "after the kernel queued it" if c.endswith("settled") else "at once"
        return [("retention", f"sender closes with a record queued, closed {when}", f"reader reads [{rec['reads_after_sender_closed_with_record_queued']}]", "", "capability")]
    if c.startswith("reader-") or c == "remote-mode-toggle":
        names = {"reader-tcflush": "reader tcflush(TCIFLUSH), kernel settled", "reader-tcflush-early": "reader tcflush(TCIFLUSH) right after the write",
                 "reader-tcsaflush": "reader tcsetattr(TCSAFLUSH), kernel settled", "reader-tcsaflush-early": "reader tcsetattr(TCSAFLUSH) right after the write",
                 "reader-icanon-toggle": "reader toggles ICANON and back", "remote-mode-toggle": "remote mode switched off and on",
                 "reader-reopen": "last close of the slave, then a new open"}
        if rec["record_survived"] is None:
            return [("retention", names[c], rec["after"], "", "capability")]
        # The cell's own flag looks only at the last read; the record counts as kept if any read returned it whole.
        kept = re.search(r"(^|: )7\b", rec["after"]) is not None
        return [("retention", names[c], f"record kept: {flag(kept)} (reads [{rec['after']}])", "", "capability")]
    if c in ("mixed-inband", "mixed-inband-isig"):
        isig = "reader leaves ISIG on" if c.endswith("isig") else "reader in raw mode (or remote mode)"
        return [("ordering", f"typed a, record REC, typed ^C, typed b on one channel; {isig}",
                 f"order read [{rec['order_read']}]; SIGINT raised {rec['sigint_raised']}; typed and record distinguishable: {flag(rec['typed_and_record_distinguishable'])}", "", "capability")]
    if c == "isig-header":
        return [("ordering", "frame in band, reader leaves ISIG on, length byte is 0x03 (the interrupt character)",
                 f"{rec['frame']}: reader gets [{rec['reader_gets']}]; SIGINT raised {rec['sigint_raised']}", "", "capability")]
    if c == "mixed-toggle":
        return [("ordering", "remote mode on for one record between ordinary typed bytes", f"typed ab, record REC, typed cd+newline: reads [{rec['reads']}]; second read text \"{rec['second_read_text']}\" (the typed ab never arrived)", "", "capability")]
    if c in ("mixed-twofd", "mixed-twofd-late-reader", "mixed-onchannel"):
        case = {"mixed-twofd": "keys on a pty, records on the channel; sent 1 A 2 B back to back; reader prefers typed bytes",
                "mixed-twofd-late-reader": "as above, reader starts 3 ms late",
                "mixed-onchannel": "keys and records both carried on the channel"}[c]
        extra = f"; frames the library had already read ahead (a poll on the descriptors would miss them): {rec['frames_hidden_in_library_buffer']}" if rec.get("frames_hidden_in_library_buffer") else ""
        return [("ordering", case, f"sent 1 A 2 B; orders read: {rec['orders_read']}{extra}", f"{rec['trials']} trials", "capability")]
    if c == "cost":
        what = (f"{rec['size']}-byte records, {rec['records']} sent: {rec['ns_per_record_best_of_3']:.0f} ns per record (best of 3, one sender process and one reader process); "
                f"library syscalls per record: send {rec['send_syscalls_per_record']}, receive {rec['recv_syscalls_per_record']}; "
                f"library copy bytes per record: send {rec['library_copy_bytes_send']:.0f}, receive {rec['library_copy_bytes_recv']:.0f}")
        return [("cost", f"throughput and library work, {rec['size']}-byte records", what, f"{rec['delivered']}/{rec['records']}", "cost")]
    raise SystemExit(f"no row for cell {c}")


def judged_rows(directory, os_name, evidence):
    rows = []
    for path in sorted(directory.glob("successor-*.jsonl")):
        parts = path.stem.split("-", 2)
        adapter, variant = parts[1], parts[2] if len(parts) > 2 else ""
        events = [json.loads(line) for line in path.read_text().splitlines() if line]
        verdict = judge_events(events)
        reads = {e["reader"]: bytes.fromhex(e["data"]["hex"]) for e in events if e["ev"] == "path.read"}
        acks = [(e["status"], e["evidence"]) for e in events if e["ev"] == "op.acknowledged"]
        case = {"": "reader A reads 3 bytes of the record and exits; successor B reads",
                "unread": "reader A exits without reading; successor B reads",
                "tagged": "A reads 3 bytes and exits; the record carries its recipient, B refuses what is not its own, the sender waits for B's report",
                "tagged-unread": "A exits without reading; the record carries its recipient, B refuses what is not its own, the sender waits for B's report"}[variant]
        got = "; ".join(f"{r} read {v!r}" for r, v in sorted(reads.items()))
        ack = ", ".join(f"{s} ({e})" for s, e in acks) or "none given"
        judged = ", ".join(f"{k} {v}" for k, v in verdict.items() if v != "n/a")
        rows.append(("retention", f"change of reader: {case}", adapter, os_name,
                     f"{got}; sender told: {ack}; judge: {judged}", "", "measured", "capability", f"{evidence}/{path.name}"))
    return rows


def lib_sizes(source):
    """Non-blank, non-comment lines between the lib:NAME markers of bsdrecord.c."""
    text = source.read_text()
    sizes = {}
    for name, body in re.findall(r"/\* ---- lib:(\w+) begin \*/(.*?)/\* ---- lib:\1 end \*/", text, re.S):
        lines = [l for l in body.splitlines() if l.strip() and not l.strip().startswith(("/*", "*", "//"))]
        sizes[name] = len(lines)
    return sizes


STATIC = [
    # property, case, adapter, os, result, n, class, kind, evidence
    ("copies", "kernel copies between the sender's buffer and the reader's", "seqpacket", "Linux 6.18",
     "2: skb_copy_datagram_from_iter on send, skb_copy_datagram_msg on receive", "2", "source-established", "cost",
     "linux v6.18 net/unix/af_unix.c L2166 (unix_dgram_sendmsg, used by seqpacket), L2643"),
    ("copies", "kernel copies between the sender's buffer and the reader's", "stream", "Linux 6.18",
     "2: skb_copy_datagram_from_iter on send, skb_copy_datagram_msg on receive", "2", "source-established", "cost",
     "linux v6.18 net/unix/af_unix.c L2485 (unix_stream_sendmsg), L3134"),
    ("copies", "kernel copies between the sender's buffer and the reader's", "ttyframe", "Linux 6.18",
     "5: copy_from_iter into write_buf, memcpy into the flip buffer, memcpy into the line discipline read_buf, memcpy into the read kernel buffer, copy_to_iter to the reader",
     "5", "source-established", "cost",
     "linux v6.18 drivers/tty/tty_io.c L1003 and L867, tty_buffer.c L315, n_tty.c L1516 (raw path) and L1962"),
    ("copies", "kernel copies between the sender's buffer and the reader's", "seqpacket", "OpenBSD 7.7",
     "2: m_getuio copies in with uiomove, soreceive copies out with uiomove", "2", "source-established", "cost",
     "openbsd sys/kern/uipc_socket.c L683, L769, L1100 at db0194835ccc"),
    ("copies", "kernel copies between the sender's buffer and the reader's", "stream", "OpenBSD 7.7",
     "2: as seqpacket", "2", "source-established", "cost", "openbsd sys/kern/uipc_socket.c L683, L769, L1100 at db0194835ccc"),
    ("copies", "kernel copies between the sender's buffer and the reader's", "remote", "OpenBSD 7.7",
     "3 per byte: uiomove into a 100-byte stack buffer, b_to_q into the canonical clist, then ureadc(getc()) one byte at a time to the reader",
     "3", "source-established", "cost", "openbsd sys/kern/tty_pty.c L526, L536, L311 at db0194835ccc"),
    ("copies", "kernel copies between the sender's buffer and the reader's", "ttyframe", "OpenBSD 7.7",
     "same path as remote mode without the end marker: uiomove, b_to_q, then the line discipline's input queues; not read line by line here",
     "", "deduction", "cost", "openbsd sys/kern/tty_pty.c ptcwrite; the line discipline path was not read for this table"),
    ("copies", "library copies in user space", "all", "both",
     "none for remote and seqpacket; stream and ttyframe copy the frame once on send (a resident frame) and once on receive (out of the read-ahead buffer)", "", "measured", "cost",
     "cost cells: library_copy_bytes_send and library_copy_bytes_recv"),
    ("deployment", "who has the handle without being told", "remote", "OpenBSD 7.7",
     "the slave, which every program in the session already holds as stdin; remote mode is per pty and the slave cannot ask whether it is on", "", "source-established", "capability",
     "e2-results.md what a sender and reader must implement"),
    ("deployment", "who has the handle without being told", "seqpacket", "both",
     "only a process that was handed the descriptor or the path (inheritance, SCM_RIGHTS, an environment variable); a program that opens /dev/tty or reads stdin never sees it", "", "deduction", "capability",
     "by construction: a socket is not reachable from the pty"),
    ("deployment", "who has the handle without being told", "stream", "both",
     "as seqpacket; ttyframe is reachable by whatever holds the slave, but only a reader that parses frames understands it", "", "deduction", "capability",
     "by construction"),
    ("deployment", "route through ssh and multiplexers", "all", "both",
     "none of the four crosses a byte-stream hop as a record: a pty record exists between one master and its reader, a socket between two local processes; each hop must re-issue the operation", "", "source-established", "capability",
     "e2-results.md the route; RFC 4254 has no request that carries boundaries or switches sshd's pty into remote mode"),
    ("deployment", "foreground gating of the read", "remote", "OpenBSD 7.7",
     "a background reader gets SIGTTIN on the slave; a socket reader has no such gate", "", "source-established", "capability",
     "openbsd sys/kern/tty_pty.c L291-L299 per source-audit.md; not measured here"),
]

OBLIGATIONS = [
    # adapter, os, text, the cell that shows each obligation
    ("remote", "OpenBSD 7.7",
     "sender: cap each write at 8191 and treat a short count as a failed operation; copy the record into resident memory first; keep its own queue (one record pending); never switch remote mode while input is pending; learn the outcome some other way. "
     "reader: read with at least 8192 bytes; treat a 0 read as an empty record but also as end; stay in canonical mode; never flush; learn out of band that remote mode is on",
     "oversize, fault-small, cold-page, backpressure, short, empty, reader-*, remote-mode-toggle, teardown-sender"),
    ("seqpacket", "both",
     "sender: keep records under the socket buffer (212960 bytes on Linux, 32768 on OpenBSD) or get EMSGSIZE; hand the descriptor to the reader; send a record carrying its recipient. "
     "reader: pass MSG_TRUNC awareness or lose the excess without a report; a zero-length record is not distinguishable from end of input on Linux and is not delivered at all on OpenBSD",
     "maxsize, short, empty, change of reader"),
    ("stream", "both",
     "sender: build the frame in resident memory or write it direct and accept a stream that wedges when the copy faults after the first chunk; finish partial writes; "
     "reader: reassemble from a read-ahead buffer, consult that buffer as well as the descriptor before polling, discard the excess of a truncated record, and treat end of input inside a frame as an error",
     "fault-large, oversize, mixed-twofd, short"),
    ("ttyframe", "both",
     "everything stream needs, and: put the slave in raw mode with ISIG off, since a frame byte equal to the interrupt character (including a length byte of 3) raises SIGINT and discards queued input; "
     "finish partial writes at the pty buffer size (a 4 MiB attempt took 11776 or 13824 bytes on Linux, 8190 on OpenBSD); accept that a master close discards frames still queued",
     "mixed-inband-isig, maxsize, teardown-sender, fault-large"),
]


def main(rc_dir, out):
    rc_dir = Path(rc_dir)
    rows = []
    for guest, os_name in GUESTS:
        directory = rc_dir / f"records-{guest}"
        if not directory.is_dir():
            continue
        evidence = f"target/rc/records-{guest}"
        for path in sorted(directory.glob("cells-*.jsonl")):
            for line in path.read_text().splitlines():
                rec = json.loads(line)
                for prop, case, result, n, kind in cell_rows(rec, evidence):
                    rows.append((prop, case, rec["transport"], os_name, result, n, "measured", kind, f"{evidence}/{path.name}"))
        rows += judged_rows(directory, os_name, evidence)
    rows += STATIC
    sizes = lib_sizes(HERE / "bsdrecord.c")
    for adapter, os_name, text, cells in OBLIGATIONS:
        lines = {"remote": sizes["remote"], "seqpacket": sizes["seqpacket"], "stream": sizes["stream"], "ttyframe": sizes["stream"] + sizes["ttyframe"]}[adapter]
        rows.append(("obligations", "what the sender and reader must each do", adapter, os_name, f"{text}. Adapter code in bsdrecord.c: {lines} lines (non-blank, non-comment); this counts the adapter alone, not the work the obligations above add",
                     str(lines), "measured (code size), deduction (list)", "cost", f"cells: {cells}"))
    with open(out, "w", newline="") as handle:
        writer = csv.writer(handle, delimiter="\t", lineterminator="\n")
        writer.writerow(COLUMNS)
        writer.writerows(rows)
    print(f"{len(rows)} rows; legend: {LEGEND}")


if __name__ == "__main__":
    main(*sys.argv[1:3])
