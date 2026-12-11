# Check Zulip message and topic text before sending

```rust
use text_policy::{Profile, Verdict};

let result = Profile::preset("zulip-message@2026-12")?.apply(message, budget)?;
if result.verdict == Verdict::Pass {
    // Send the checked message body.
}
```

Use the message preset and `zulip-topic@2026-12` before sending through the API. They count trimmed text and refuse drafts that would be truncated by the default limits. Check organization limits and use the composer when targeting the web route. [13.4 body rules](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/message.py#L213-L225) · [13.4 topic rules](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/string_validation.py#L8-L27)

Read your organization's message and topic limits, then apply the count for the route you use. Zulip 13.4 defaults to 10,000 for a message and 60 for a topic. The web composer counts UTF-16 units and the send API counts Unicode scalars. Use the organization's Markdown preview to check the rendered message before publishing. [Server limits](https://zulip.com/api/register-queue#response) · [Web message check](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_validate.ts#L1139-L1158) · [Web topic check](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_setup.ts#L752-L776) · [Render a message](https://zulip.com/api/render-message)

## Get the limits

Call `POST /api/v1/register` on your organization with `fetch_event_types` including `realm` and read `max_message_length` and `max_topic_length`. A Unicode scalar is one Unicode character value. `😀` is one scalar and two 16-bit UTF-16 units, so 5,001 copies exceed the default web message limit and stay within the default send API length limit. [Register an event queue](https://zulip.com/api/register-queue#response) · [13.4 message default](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zproject/default_settings.py#L700-L704) · [13.4 topic constant](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/models/constants.py) · [Web length check](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_validate.ts#L1139-L1158)

## Message body

<a name="zulip-message-length"></a>

| Route | Zulip 13.4 behavior |
| --- | --- |
| Web composer | Checks UTF-16 length after `trimEnd()`, blocks overlong or whitespace-only text, and strips initial LF before sending. Initial spaces can still start a code block. [Length check](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_validate.ts#L1139-L1158) · [Blank check](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_validate.ts#L1204-L1219) · [Compose field text](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_state.ts#L93-L116) |
| Send API | Strips trailing Python whitespace and then initial LF. Refuses an empty body or any remaining U+0000. Truncates overlong text and appends `\n[message truncated]`. At the default 10,000-scalar limit it keeps 9,980 scalars. A cut can split a visible character or Markdown construct. [Body normalization and truncation](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/message.py#L213-L225) · [Send path](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/actions/message_send.py#L1861-L1906) |
| Edit API | Applies the same body cleanup and truncation. An empty or Python-whitespace-only edit becomes `(deleted)`. [Edit preparation](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/actions/message_edit.py#L1660-L1696) |

Count the Markdown source before formatting, including link targets, punctuation and emoji shortcodes. Check indentation and trailing whitespace when pasting code. Zulip's renderer can convert mentions, links, emoji and organization-specific link patterns. Review those changes in the preview. [Published input limit](https://zulip.com/api/send-message#parameters) · [Formatting help](https://zulip.com/help/format-your-message-using-markdown) · [Code fixtures](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/tests/fixtures/markdown_test_cases.json#L9-L75) · [Rendering context](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/markdown/__init__.py#L2634-L2684)

## Channel topic

<a name="zulip-topic-length"></a>

The web field strips CR and LF and truncates its trimmed value to the first 60 UTF-16 units at the default limit. A cut can split a supplementary character such as `😀`. The send API trims the topic and maps exact `general chat` or `(no topic)` to the empty topic. It refuses control characters, surrogates and the 66 Unicode noncharacters before truncating. At the default limit a valid overlong topic becomes the first 57 scalars plus `...`. Channel settings determine whether an empty or named topic is allowed. [Paste and input handler](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_setup.ts#L752-L776) · [Field trimming](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_state.ts#L93-L116) · [Empty-topic mapping](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/topic.py#L382-L391) · [Topic character check](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/string_validation.py#L8-L35) · [Topic truncation](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/message.py#L213-L238) · [Channel policy](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/actions/message_send.py#L1961-L1967)

## Preview without publishing

In the composer, select **Preview** and wait for the server result. To do the same from an API client, send the URL-encoded form field `content` to `POST /api/v1/messages/render` on your organization. Authenticate with HTTP Basic auth using the account email and API key. The returned `rendered` field contains HTML. For example, `**foo**` becomes `<p><strong>foo</strong></p>`. [Web Preview](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/web/src/compose_ui.ts#L1762-L1827) · [Render API](https://zulip.com/api/render-message) · [Request format](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/openapi/zulip.yaml#L10062-L10103)

For Zulip 13.4 the Render API refuses raw text above the scalar limit. It renders the field as supplied, while the Send API cleans and truncates it first. Preview the body that will reach rendering if you need to predict what Send displays. Sending still depends on the topic, recipients and permissions, and live previews can change the eventual display. [Render handler](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/views/message_send.py#L165-L186) · [Send normalization](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/lib/message.py#L213-L225) · [Send errors](https://zulip.com/api/send-message#response) · [Render API parameters](https://zulip.com/api/render-message#parameters)

To check a local validator or preview, use Zulip's Markdown, Send API and Render API tests. [Markdown fixtures](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/tests/fixtures/markdown_test_cases.json) · [Send tests](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/tests/test_message_send.py#L1470-L1554) · [Render API tests](https://github.com/zulip/zulip/blob/3bd23e7c55d85c36b6c018be8766410cc20a6521/zerver/tests/test_markdown.py#L3954-L3981)
