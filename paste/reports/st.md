# st: filter signal characters and ESC in selection pastes

st passes pasted `^C`, `^\` and `^Z` through to the kernel terminal device, which can act on them as interrupt, quit and suspend signals. Filter those three characters and ESC in `selnotify()` in `x.c` with bracketed paste on or off. [Selection handler][st-selection]

The selection handler in st 0.9.3 converts line feeds to carriage returns and writes the four controls unchanged. ESC can begin a closing marker inside the pasted text. Stripping it preserves the boundary in bracketed paste, the mode that wraps the text in markers for the receiving application. [0.9.3 source archive][st-release] · [What terminal paste must guarantee][model]

The 2017 proposal strips ESC from bracketed pastes and went unmerged. The 2025 discussion covers why the kernel can act on pasted signal characters in either mode. [2017 patch][st-2017] · [2025 reply][st-2025]

VTE’s 2015 filter covered both paste modes and also protected the closing marker. [Paste safety history](../docs/prior-art.md#timeline)

[st-release]: https://dl.suckless.org/st/st-0.9.3.tar.gz
[st-selection]: https://repo.or.cz/st.mirror.git/blob/fdaadd5b1e1bc900769b3c38031c0a658e5cd4da:/x.c
[st-2017]: https://lists.suckless.org/hackers/1711/15672.html
[st-2025]: https://lists.suckless.org/dev/2505/35859.html
[model]: ../docs/model.md
