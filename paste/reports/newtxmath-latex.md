# newtxmath and LaTeX: supply Unicode mappings for math delimiters

Add NewTX’s missing math glyph names to the existing `\pdfglyphtounicode` block in `newtxmath.sty`. In newtxmath 1.754, their codes have no entries in `/ToUnicode`, the PDF font table that supplies extracted characters. The pdfLaTeX format from LaTeX 2026-06-01 already supplies the standard names for TeX’s math-extension font (CMEX). [Missing names in msharpe #7][newtx] · [LaTeX #2010][latex-pr]

## Map the remaining NewTX names

Start with `barex` → `|` (U+007C) and `bardblex` → `∥` (U+2225). The gaps also include wide hats and tildes, pieces of tall delimiters, and the double brackets. In pdfx’s candidate `glyphtounicode-ntx.tex`, the four sized `dblbracketright{big,Big,bigg,Bigg}` entries need U+27E7 (`⟧`). They currently use U+27E6 (`⟦`). Use the full inventory in #7 to review each value before copying it into the package. [Glyph inventory and candidate-file corrections][newtx]

## Load the standard CMEX names in pdfLaTeX on TeX Live 2025

Add `\input{glyphtounicode-cmex}` before `\documentclass` and rebuild with pdfLaTeX and Unicode map generation enabled. The file maps `parenleftbig` to U+0028 U+FE01, a left parenthesis followed by a size selector. [Kernel load][latex-load] · [CMEX mapping][latex-map]

[latex-load]: https://github.com/latex3/latex2e/blob/7c8574ae28a5b257f7b92cc1e5e317255644e40d/base/ltfinal.dtx#L715-L718
[latex-map]: https://github.com/latex3/latex2e/blob/7c8574ae28a5b257f7b92cc1e5e317255644e40d/base/ltfinal.dtx#L1728-L1729
[latex-pr]: https://github.com/latex3/latex2e/pull/2010
[newtx]: https://github.com/LaTeX-Package-Repositories/msharpe/issues/7
