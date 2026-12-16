# Design and verify a text interface

Start with what the user meant to do, then specify what the receiver needs to preserve and how you will verify it. For a title stored as `A & B`, keep the original spelling, encode it as `A &amp; B` when generating HTML, and check that the rendered title reads `A & B`.

## Name the property and boundary

A property is something the user needs the interface to preserve. The boundary is where one component passes text to another. Put each rule where the component still has the information and control it needs.

| Property | What the interface must preserve | Example |
| --- | --- | --- |
| Representation | The spelling or structure needed later | Keep the exact title bytes for later comparison. |
| Presentation | The distinctions the reader needs to see | Show invisible characters by name when inspecting copied text. |
| Interpretation | The meaning of the text in the receiving format | Encode an ampersand as text when generating HTML. |
| Operation | The action the user requested | Insert pasted lines for editing and require a separate press of Enter to submit them. |
| Recipient | The field, buffer or program the user chose | Keep a paste with the foreground program that was meant to read it. |
| Lifecycle | The outcome after completion, cancellation or interruption | Hold or discard unread paste bytes when its reader exits. |

Keep a distinction until every decision that needs it has been made. Once an interface turns two inputs that need different handling into the same bytes, and nothing else tells them apart, no later component can. A pasted U+0003 reaches the tty as the same byte as a typed Ctrl+C, so the tty cannot tell data from an interrupt. [PDF-to-terminal case](../paste/cases/pdf-to-terminal.md)

Unicode Normalization Form C (NFC) gives `e\u{0301}` and `é` the same spelling. Preserve the source bytes if you need to tell those spellings apart after normalization. [Normalization and lines](../text-policy/docs/policies.md#normalization-and-lines)

## State the contract

Name the input encoding, intended use, allowed changes, and result on invalid or incomplete input. Give each rule an ID that changes when its behavior changes. For example, `text-policy` inspects the original bytes by default. Reject `tag-payloads@1` to refuse unexplained tag payloads, runs of Unicode characters that encode ASCII and usually stay invisible. Request a repair when you need to change the text. [Rust API](../text-policy/docs/design.md) · [Field profiles and rules](../text-policy/docs/policies.md)

Define how values are compared as well as which values pass. The IETF’s PRECIS framework defines separate rules for preparing, enforcing and comparing Unicode strings in protocol fields such as usernames. [RFC 8264](https://www.rfc-editor.org/rfc/rfc8264.html#section-3)

## Test what the receiver can rely on

- **Check the record.** Record each rule ID with its action and distinguish a pass, refusal and incomplete result. For example, `non-nfc@1` can refuse a decomposed spelling or repair it, depending on the action.
- **Compare the input and result.** For a claim of byte preservation, compare the recovered bytes with the original input. For an edit, test both the expected change and what should survive it. [`lossless_recovery_and_budgets_at_every_input_boundary` in conformance.rs](../text-policy/tests/conformance.rs)
- **Exercise the action.** If the application promises to refuse a value, send it through the real entry point and verify that it cannot reach the action. Test ordinary input that should still succeed.

Check the contract across handoffs as well. A terminal can identify when the user pastes, and a shell can see when its foreground job exits. To verify that one paste stayed with its intended reader, check what both readers received and whether the shell executed a later line. [Paste handoff contract](../paste/docs/model.md) · [Guard checks](../paste/tests/README.md) · [When a component cannot tell when to act](limits-of-local-integrity.md)
