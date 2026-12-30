# Headphone EQ Data Notice (CC BY-SA 4.0)

Headphone EQ data (`headphones_v1.fphq.deflate`) and its packing script (`pack.py`) are
adapted from the Open Parametric Resource for Audio (OPRA,
https://github.com/opra-project/OPRA, commit `65bd1a0bb05c81f56f26cece3bb63324c730a5f5`,
23 December 2026) by the OPRA Contributors, including presets from oratory1990, AutoEQ
(https://github.com/jaakkopasanen/AutoEq, MIT License, Copyright (c) 2018-2022 Jaakko
Pasanen), and Rtings/AutoEQ.

Licensed under Creative Commons Attribution-ShareAlike 4.0 International
(https://creativecommons.org/licenses/by-sa/4.0/), provided as-is without warranty
(Section 5).

Changes in featherplay: removed 1 empty entry, 2 test entries (2 test curves), and 8 curves
using >10 bands or low-pass filters; merged 2 exact folded-name vendor pairs and 116
exact-name duplicate models; deduplicated 264 identical curves and dropped 6 older unlinked
same-label revisions; stripped 428 zero-gain bands; ordered a default curve per model; and
packed the resulting 712 vendors, 6,111 models, 12,314 curves, and 119,992 filter bands
into an offline binary (`FPHQ` v1, 442,311 bytes raw DEFLATE).

This adapted dataset and `pack.py` are likewise licensed under CC BY-SA 4.0. featherplay
is not affiliated with or endorsed by OPRA or Roon Labs.

## Upstream AutoEQ Notice

This database includes data from the AutoEQ project (https://github.com/jaakkopasanen/AutoEq).

```
MIT License

Copyright (c) 2018-2022 Jaakko Pasanen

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
