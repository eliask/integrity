# Licenses for bounded-unicode and text-policy

- Keep the [project MIT notice](#project-mit-notice) with the crate's code and documentation.
- Keep the [upstream MIT notice](#upstream-mit-notice) and the [upstream Unicode notice](#upstream-unicode-notice) with the normalizer adapted from `unicode-normalization` 0.1.26.
- Keep the separate [Unicode 18 notice](#bundled-unicode-18-data) with the bundled data and the tables generated from it.
- Keep the [twitter-text Apache-2.0 notice](../../../text-policy/src/profile/x/licenses/twitter-text.txt) and the [twemoji-parser MIT notice](../../../text-policy/src/profile/x/licenses/twemoji-parser.txt) with the X preset.

## project MIT notice

```text
Copyright (c) 2026 The integrity contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Upstream MIT notice

```text
Copyright (c) 2015 The Rust Project Developers

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## Upstream Unicode notice

```text
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2023 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```

## Bundled Unicode 18 data

Keep the [Unicode 18 license and copyright notice](../../tools/ucd-18.0.0/UNICODE-LICENSE.txt) with the bundled data and tables generated from it.

The notice covers `Scripts.txt`, `ScriptExtensions.txt`, `PropertyValueAliases.txt` and the writing-system tables derived from them. [Scripts.txt](../../tools/ucd-18.0.0/Scripts.txt) · [ScriptExtensions.txt](../../tools/ucd-18.0.0/ScriptExtensions.txt) · [PropertyValueAliases.txt](../../tools/ucd-18.0.0/PropertyValueAliases.txt) · [Unicode property tables](../generated_properties.rs) · [Policy tables](../../../text-policy/src/generated_properties.rs)

It also covers the UTS #39 18.0.0 input `IdentifierStatus.txt` and the limited pack tables derived from it. The input came from Unicode Security's `latest/` directory on 2026-12-12 because the versioned 18.0.0 path returned HTTP 404. [Unicode Security download](https://www.unicode.org/Public/security/latest/) · [IdentifierStatus.txt](../../tools/ucd-18.0.0/IdentifierStatus.txt)

The same notice covers `Unihan_DictionaryLikeData.txt`, `Unihan_OtherMappings.txt` and the Han repertoire derived from their `kUnihanCore2020` and `kJIS0213` properties. Both files came from Unicode 18.0.0 `Unihan.zip` with SHA-256 `4c93ea9c1f636451729a840978f1667a53886af37ba854fdcce109721c63d43e`. [Unicode 18.0.0 Unihan.zip](https://www.unicode.org/Public/18.0.0/ucd/Unihan.zip) · [Unihan_DictionaryLikeData.txt](../../tools/ucd-18.0.0/Unihan_DictionaryLikeData.txt) · [Unihan_OtherMappings.txt](../../tools/ucd-18.0.0/Unihan_OtherMappings.txt)
