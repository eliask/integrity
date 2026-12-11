# Count and format Telegram Bot API messages

```rust
use text_policy::{Profile, Verdict};

let result = Profile::preset("telegram-message@2026-12")?.apply(literal_text, budget)?;
if result.verdict == Verdict::Pass {
    // Send literal_text with parse_mode unset.
}
```

Use the message preset and `telegram-caption@2026-12` for literal Bot API text with `parse_mode` unset and no explicit entities. Each reports its UTF-8 byte limit and the Unicode scalar count after literal cleanup. For formatted requests, check the text after entity parsing and check the raw byte limit on the original field. [10.5 byte guard](https://github.com/tdlib/telegram-bot-api/blob/5df614c91dab8662cfbb24a501ec89949fdcfebb/telegram-bot-api/Client.cpp#L12550-L12559) · [TDLib 1.8.71 cleanup](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/misc.cpp#L80-L152)

Leave `parse_mode` unset for literal `sendMessage` text. Count the result after parsing and cleanup, with **1–4,096 Unicode scalars** for a text message and **0–1,024** for a photo caption. A scalar is one Unicode character value. [Sending text](https://core.telegram.org/bots/api#sendmessage) · [Bot API caption limit](https://core.telegram.org/bots/api#sendphoto) · [Service configuration](https://core.telegram.org/constructor/config)

Telegram refuses a message made only of nonbreaking spaces. A bot caption retains those spaces, so 1,025 copies of U+00A0 exceed the caption limit. [TDLib empty-text check](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L4658-L4666) · [Bot formatting options](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L4745-L4751) · [Caption check](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageContent.cpp#L5868-L5873)

## Apply the two length checks

A Bot API 10.5 reference server checks the decoded field against 32,768 UTF-8 bytes before it parses markup or explicit entities. Above that it returns HTTP 400, `Text is too long`. The later scalar limit applies to the remaining text, including link labels and emoji fallback text. For example, 4,096 copies of `😀` use 16,384 UTF-8 bytes and 4,096 scalars. `editMessageText.text` has the same 1–4,096 post-parse limit. [Bot API server byte guard](https://github.com/tdlib/telegram-bot-api/blob/5df614c91dab8662cfbb24a501ec89949fdcfebb/telegram-bot-api/Client.cpp#L12550-L12589) · [Bot API limit](https://core.telegram.org/bots/api#sendmessage) · [Bot API edit limit](https://core.telegram.org/bots/api#editmessagetext) · [TDLib scalar counting](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/tdutils/td/utils/utf8.h#L18-L29)

TDLib 1.8.71 turns `a\tb\r\nc` into `a b\nc` before sending. It keeps LF, removes CR, replaces the other U+0000–U+001F controls with spaces and strips certain other characters, including U+2028–U+202E, U+030A, U+0333 and U+033F. Space and LF trimming can shift or shorten spans. For a run of U+200E and U+200F direction marks, all but the last become U+200C. Check the minimum length for your field after cleanup. [TDLib `clean_input_string` and `replace_offending_characters`](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/misc.cpp#L57-L152) · [TDLib cleanup with entities](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L3998-L4130) · [TDLib trimming](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L4354-L4424) · [TDLib blank-text check](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/misc.cpp#L153-L244)

## Set formatting

For MarkdownV2, set `parse_mode` to `MarkdownV2`. In ordinary text and link labels, double each literal backslash and prefix each literal character in ``_*[]()~`>#+-=|{}.!`` with a backslash. For example, `C:\\draft\!` displays as `C:\draft!`, and `*Save*` yields bold `Save`. Escape backticks and backslashes inside code, and closing parentheses and backslashes inside a parenthesized target. Apply these escapes before JSON or form encoding. [Published MarkdownV2 syntax](https://core.telegram.org/bots/api#markdownv2-style) · [TDLib `parse_markdown_v2`](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L1974-L2315)

For HTML, set `parse_mode` to `HTML`. Escape literal `<`, `>` and `&` in text with `&lt;`, `&gt;` and `&amp;`. For example, `😀 &amp; <b>é</b>` displays as `😀 & é` with `é` in bold. Quote attributes and use `&quot;` for a literal double quote inside a double-quoted value. Use supported paired tags and an actual LF for a line break. The parser consumes tags and URL targets and retains the visible text. [Published HTML syntax](https://core.telegram.org/bots/api#html-style) · [TDLib `parse_html`](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L3179-L3451)

## Set entity ranges

An entity gives a substring a style or extra data such as a link target. When supplying explicit entities, leave `parse_mode` unset and count each zero-based `offset` and `length` in UTF-16 units. A scalar above U+FFFF takes two units, so `é` starts at offset 5 in `😀 & é`. Set these `sendMessage` fields to make it bold. [MessageEntity contract](https://core.telegram.org/bots/api#messageentity)

```json
{
  "text": "😀 & é",
  "entities": [{"type": "bold", "offset": 5, "length": 1}]
}
```

Exclude trailing whitespace from the entity's length and include it when locating the next offset. [Published offset rules](https://core.telegram.org/api/entities#computing-entity-length) · [Published nesting rules](https://core.telegram.org/bots/api#formatting-options)

Check that the range stays inside the text and that neither boundary splits a two-unit scalar. TDLib can repair conflicting spans and keeps up to 100 user-provided entities other than custom emoji, prioritizing links, quotes, code and dates over style spans. Text can survive with its formatting dropped. Custom emoji and user mentions also depend on the bot and chat. [TDLib range validation](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L3998-L4130) · [TDLib range repair](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L4259-L4289) · [TDLib outgoing spans](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/td/telegram/MessageEntity.cpp#L4573-L4657) · [Published mention and emoji conditions](https://core.telegram.org/bots/api#formatting-options)

For a local validator, use the TDLib 1.8.71 tests for parser boundaries, cleanup and invalid UTF-16 ranges. [MarkdownV2 tests](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/test/message_entities.cpp#L1472) · [HTML tests](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/test/message_entities.cpp#L1299) · [Cleanup tests](https://github.com/tdlib/td/blob/f10611ee1f03f91ddae8185483a1ccfd3d664668/test/message_entities.cpp#L793)
