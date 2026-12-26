# Working rules for this repository

Before changing a page or program output, identify what its reader needs to know or do. Examine the actual output as that reader to catch problems tests miss. Run `scripts/gate.sh` before calling the change done, since it stops on missing prerequisites or failed checks. [Prepare the offline gate](text-policy/tools/README.md#prepare-the-offline-gate).

## Evidence and public links

- Keep reproducers of possibly security-relevant defects off `master` until their report is decided, because a published reproducer cannot be withdrawn and the Linux policy forbids posting one. This covers any defect that lets one process affect another's input, memory or availability, in any layer. Commit such a reproducer on `held/<topic>`, add a matching pattern to `.git/held-patterns`, and record the hold in `notes_internal/disclosure/`. The pre-push hook refuses pushes that match.
- Keep private paths out of public pages because readers cannot follow them. Use repository-relative links for local material.
- Omit this repository’s commit IDs and link its files on `master` so readers reach current results. Use repository files to reproduce results. Name the file and function in code links so edits do not break line anchors. Pin version-dependent upstream claims to a release or commit so readers can find the stated behavior.
- When text behaves in a way that surprised you and [field notes](docs/field-notes.md) lack it, add an entry with its reproducer or source, because this knowledge is rare and otherwise lost. Add only facts about how text behaves in practice that would surprise a careful developer, not tool defaults, repository statistics, general git, CI or runtime gotchas, or packaging, so the page stays worth reading.
- Test claims that can be tested here so readers can act on them. State trial conditions and denominators so readers can compare counts. For questions that cannot be tested here, state the uncertainty and why it matters once.
- Keep literal controls confined to byte-exact demo or test inputs. Escape or name them in Markdown so the renderer cannot silently change them.

## Engineering

- Keep workspace members free of runtime and build dependencies to limit what users ship. Require a per-package rule and review for any exception. List every crates.io package in `Cargo.lock`, at its version, in [ALLOWED_DEPS.toml](ALLOWED_DEPS.toml); add a direct test dependency only when it provides an independent check worth reviewing, and review the source of any package or version you add. Keep heavy test tools in a separate workspace.
- Format Rust in the commit that changes it, so history holds no formatting-only commits. `git config core.hooksPath .githooks` enables the hooks: pre-commit refuses staged Rust that rustfmt would change, and pre-push enforces disclosure holds.
- Run Python as `uv run --offline --no-project python -I` so scripts use an isolated interpreter without fetching dependencies.
- Keep scratch files and build copies under `target/` and remove them when done so temporary copies stay out of version control and free their disk space.
- Publish analyses and results that readers outside the project can use, rewritten for them with their data and code, because results kept internal help no one else. Keep process notes, outside reviews, drafts and held material in `notes_internal/`, which Git ignores, so they persist without being published; `/tmp` is a ramdisk that loses them.

## Writing

- Give the problem or result and the recommended action in the first one to three sentences so a reader can act before reading the rationale. Give one default per target, with alternatives in notes.
- Explain unfamiliar terms on first use and put supporting links at the end of the relevant text so readers can follow the argument without detours. Keep environments and run details in evidence records unless a reader needs them for a decision.
- Use a table only for short values (a few words, numbers or a short code token per cell); put per-item prose, reproducers and links under a heading per item or in a list with bold labels, because GitHub shares a fixed width between columns, so long cells wrap into narrow strips and the table is cut off. `scripts/check-md-tables.py` checks it.
- Rewrite a page that misses the reader’s goal and delete superseded material so readers can find one current answer.
- Keep the owner’s framing decisions: the README title "Integrity engineering", its epigraph and its explanation of the project, and the repair specification that opens the paste model. Propose changes to them rather than applying them, because review against this standard alone has removed them before.
