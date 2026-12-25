# The limits of local integrity guarantees

To find out whether a component can enforce a rule, give it two event histories that require different decisions while making everything the component can observe identical. If you succeed, the design must preserve, recover, or eliminate that missing distinction.

[Design and verify a text interface](framework.md) starts from the consequence the user needs. This note takes up the case where the component asked to deliver that consequence cannot tell when to act. Throughout, the content is untrusted, the components cooperate, and the transport between them can lose information or deliver input after the intended interaction has ended. A dishonest recipient is outside its scope.

## Start with the effect

For this example, a user asks to insert selected text into a particular editing interaction. The operation may change that field once. It may neither submit the field nor supply input to another interaction. If the interaction expires before the edit takes effect, refuse the edit. For a valid request under normal service conditions, insert the text and report the result.

This is a proposed contract for an editor that can stage an edit. A streaming interface that allows partial effects needs its own contract, including what happens to an accepted prefix.

Four questions determine whether the effect is permitted.

| Question | What the answer might be |
| --- | --- |
| Which content? | The clipboard snapshot selected at the gesture, under a stated text conversion policy |
| Which recipient? | A particular live editor instance |
| Which interaction? | The pending replacement of occurrence 17 in this document |
| Which operation? | Insert literal text into the replacement field, leaving confirmation to the user |

Each answer leaves the next question open. A recipient can survive the interaction. An interaction can offer both insertion and confirmation. A request identifier can help prevent duplicate edits while saying nothing about which edit was intended.

## Find the missing distinction

In the [PDF incident](../paste/cases/pdf-to-terminal.md), a printed bracket became U+0003 on the clipboard. Given only that character, a downstream repair cannot distinguish the bracket from a source that actually contained U+0003. It can refuse the character or display it visibly. Recovering the bracket requires further evidence, such as a trustworthy glyph mapping. A perfect copy of the clipboard can still be a poor copy of the page.

The terminal chain shows the same limit one step later. Once a paste has lost its framing, the rest of it reaches the shell as the same bytes a person would type, and only typed text should run. A shell whose only evidence about the origin of its input is the byte stream cannot separate the two. The measurements show the failure happening, not the equivalence: even with a guard protecting the prompt, a pasted Ctrl+C that arrived in the few milliseconds after a command exited, before the guard took effect, let a later line run in 96 of 149 Bash trials and 178 of 178 zsh trials. A stalled paste looks like a finished one until more bytes arrive, so a receiver that ends it after a pause can recognize the late rest only by the end marker it eventually brings. An end marker that gets past the terminal framing the paste looks like the real one to everything after it; the conformance suite keeps that as a row no route can pass without a change to bracketed paste itself. [Paste at command end](../paste/evidence/2026-12-10-races.md#a-paste-as-a-command-ends) · [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass)

Now grant perfect extraction and [delivery to the intended program](../paste/docs/model.md). Consider a hypothetical editor with consecutive replacement prompts A and B. Both accept the same text.

| History | Order of events | Required effect |
| --- | --- | --- |
| Late answer | User pastes into A. A closes. B opens. The request arrives. | Refuse. Leave B untouched. |
| Current answer | A closes. B opens. User pastes into B. The request arrives. | Insert into B. |

Suppose the receiver sees only the text, the program identity and the current prompt B. The observations agree. Any decision based solely on them must give the same answer in both rows. Randomization gives the same distribution of answers. Neither can guarantee both results.

More generally, for each observation, collect the histories that can produce it. For a single decision, where each history independently specifies its permissible actions, a correct local decision rule exists precisely when every such collection shares at least one permissible action: choose one for each observation. Whether a particular implementation can compute and enforce that choice in time is a further question.

Allow refusal in both rows and the contradiction disappears. So does the promise to serve the second request. Allow a fresh question to the user and the available information changes. Prevent A from closing until its pending operations settle and the first history may become unreachable. Check how cancellation and a stalled sender affect that last design.

## Bind the request before the histories merge

One possible design gives each interaction a fresh identifier. The presentation layer associates it with the view the user acts on. The paste carries that identifier and the permitted operation through every queue. The editor checks the binding and applies the edit in one serialized step relative to changes that invalidate it.

Two tempting shortcuts fail for different reasons.

- Asking the editor for its current identifier when the message arrives labels both requests B. Even asking at the gesture can be too late if the display still shows A while the editor has advanced to B.
- Checking A on receipt and queuing an ordinary insert for later leaves a second handoff. B can open after the check and before the insert. Carry the condition to the point where the edit takes effect.

The interaction ends when something the authorization depends on changes. Moving a window need not end it. Reusing the same field for the next occurrence does. Returning to the original mode cannot revive a cancelled request. If the system cannot tell which changes matter, it can expire the interaction more often and measure the resulting refusals.

The design also assumes a reliable association between the displayed view and the request. An identifier by itself supplies neither that association nor proof of authority. The example establishes a requirement on information and ordering. It does not show that an existing terminal path supplies either.

## Let stale records be harmless

Suppose the editor exits while another component still advertises A. A replacement editor starts. It must have no way to accept the old request as input for a new interaction. For example, scope identifiers to a fresh editor lifetime and require a matching live interaction at commit. A stale advertisement can then cause a failed attempt without authorizing an edit.

A protocol that shares a stream with ordinary input adds one more requirement. An operation must stay harmless to every consumer that has not accepted responsibility for interpreting it, including while acceptance is still being negotiated. Otherwise the protocol moves the original problem into its own setup. Bracketed paste markers fail this: if a program that turned on bracketed paste exits without turning it off, the next program receives each paste as an escape followed by keys it may act on. If any program might read the stream, no nonempty in-band offer may be harmless to all of them; the design then has to constrain who reads, keep the negotiation apart, or use another channel.

Track three results separately.

- **Safety.** No successor receives the old payload and no unauthorized edit takes effect. If delivery itself is restricted, check the destination before releasing the content. A later refusal cannot undo disclosure.
- **Liveness.** Once a new interaction is available and communication resumes, a fresh valid request can complete. A stale advertisement that blocks discovery forever fails this test.
- **Reclamation.** Retired records and abandoned payloads are released within the stated resource limits. If identifiers can be reused while old requests remain deliverable, reclamation also affects safety.

A crash after the edit but before acknowledgement leaves a different uncertainty. The sender may be unable to tell whether the edit happened. A single-use interaction that expires atomically with the edit can prevent a retry from applying it again. A reusable interaction needs another way to prevent duplicate application. Neither tells the sender whether the original edit succeeded. Report an unknown outcome unless there is evidence to resolve it.

## Test the handoff

For the proposed editor, pause delivery at each queue, including the last queue inside the editor. Record which interaction the user saw, where the payload went, which field changed, whether anything was submitted and what result the sender received. Use an independent record of the intended interaction. Inferring it from the receiver’s current field would reproduce the error in the test.

1. Run both histories above with identical content. Require one refusal and one successful insertion.
2. Keep A visible while the editor advances to B. Paste against the old view. B must receive nothing.
3. Close A and open an identical-looking replacement before releasing the request. Repeat across an editor restart with the old advertisement still present.
4. Hold the request after validation. Try to advance to B. Either the edit completes against A before the transition or the transition invalidates it. No ordering permits an edit to B.
5. Drop the acknowledgement after a successful edit. Check the reported uncertainty or recovered result and count effects across any retry.
6. After each interruption, issue a fresh valid request and check eventual cleanup separately.

These are proposed acceptance tests. The [existing paste cases](../paste/README.md) cover specific routes and make narrower claims.

## Give the whole operation a maintainer

A sender can promise to label every paste correctly. A queue can promise to preserve every byte of its payload. An editor can promise to check every label it receives. All three promises can hold while the queue drops the label and the editor accepts unlabelled input as typing.

The same happens with real components. A terminal that removes every control character from a paste still sends the UTF-8 for `ă`, bytes C4 83, because neither encodes one. With `stty istrip`, the terminal device clears the high bit of each byte, so the reader receives `D` and Ctrl+C. The terminal kept its promise, since what it sent contained no control character, and the reader was interrupted anyway. [Probe 26-istrip](../paste/evidence/2026-12-15-tmux-stages.md#what-each-probe-does)

Restoring saved state has the same gap. zsh puts back its saved terminal settings before every command, but a line-editor widget that calls `zle -I` after a message or a warning overwrites the saved copy with the editor's own settings. The restore then faithfully reinstates the wrong settings: in stock zsh 5.9, Ctrl+Z stops working in the next command.

So does applying settings for a component's lifetime. zsh's line editor keeps its editing settings while it runs widgets, completion functions and hooks, not only while it reads a line. A change that stopped a pasted Ctrl+C from discarding the rest of the paste therefore also stopped Ctrl+C from discarding a line typed ahead during those operations. Filtering input assumes later steps preserve the result, restoring settings assumes the saved copy is still valid, and applying settings for an editor's lifetime assumes that lifetime matches the operation. Each assumption crosses a boundary, sometimes one in time, that the local step cannot check. [ZLE measurements](../paste/evidence/2026-12-16-zle-noflsh.md)

For each handoff, write down what the next component assumes and where the previous one guarantees it. In this example the queue must preserve the operation and its binding, and the receiving path must prevent a missing binding from silently becoming a different kind of input. Someone must also check that the deployed route actually uses that path.

The smallest useful assignment is to maintain the paired histories across releases, name the affected routes, publish the last verified result and reopen the issue when either row regresses. The person doing that may have no authority to change any of the programs. Identify who can change each side of the handoff and who can withdraw the end-to-end claim while the gap remains.

A useful test of that arrangement is to remove the person who first traced the failure. When the next queue is added, what causes anyone to run both histories again?
