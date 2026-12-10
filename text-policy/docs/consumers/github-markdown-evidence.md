# Compare control characters in GitHub Markdown and cmark-gfm

Use the Markdown API to check how GitHub renders a draft. On 2026-12-11, `POST https://api.github.com/markdown` with `mode=gfm` returned U+FFFD for U+0003 in prose, inline code and fenced code. The pinned standalone `cmark-gfm` parser preserves U+0003 in HTML. [Markdown rendering API](https://docs.github.com/en/rest/markdown/markdown#render-a-markdown-document) · [Markdown request JSON](github-markdown-request.json) · [Returned HTML](github-markdown-response.html)

## Standalone cmark-gfm

Run this with the pinned `cmark-gfm` 0.29.0.gfm.14 build. Between `61` (`a`) and `62` (`b`), expect `ef bf bd` (U+FFFD) in the first paragraph and `03` (U+0003) in the second. The third paragraph decodes `&#3;` to U+0003 in prose and keeps the reference literal inside `<code>`. [`S_parser_feed` in blocks.c](https://github.com/github/cmark-gfm/blob/7fe8904ee31fa24b772ae565c4908b1394850de6/src/blocks.c) · [`houdini_escape_html0` in houdini_html_e.c](https://github.com/github/cmark-gfm/blob/7fe8904ee31fa24b772ae565c4908b1394850de6/src/houdini_html_e.c) · [`houdini_unescape_ent` in houdini_html_u.c](https://github.com/github/cmark-gfm/blob/7fe8904ee31fa24b772ae565c4908b1394850de6/src/houdini_html_u.c)

```sh
printf 'a\000b\n\na\003b\n\na&#3;b `a&#3;b`\n' | cmark-gfm | od -An -tx1
```

For broader parser checks, use the Markdown vectors and the API tests for NUL and line endings. [GFM 0.29-gfm](https://github.github.com/gfm/) · [Markdown vectors in test/spec.txt](https://github.com/github/cmark-gfm/blob/7fe8904ee31fa24b772ae565c4908b1394850de6/test/spec.txt) · [`utf8` and `line_endings` in api_test/main.c](https://github.com/github/cmark-gfm/blob/7fe8904ee31fa24b772ae565c4908b1394850de6/api_test/main.c)
