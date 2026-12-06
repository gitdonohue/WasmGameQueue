# Licensing and attribution — BosWars Web

## License of this example

Copyright (C) 2026 WasmGameQueue contributors.

**BosWars Web** is free software: you can redistribute it and/or modify it under the terms of the
**GNU General Public License, version 2 only** (`GPL-2.0-only`), as published by the Free Software
Foundation. The full license text is in [`LICENSE`](LICENSE).

This license applies to the contents of `examples/boswars/` in the WasmGameQueue repository:
the Rust game logic, static data packs, browser front-end, session controller, tests, build
scripts and generated codecs. It does not license the rest of the WasmGameQueue repository, which
has no separate license file.

`GPL-2.0-only` is compatible with Bos Wars as a whole. Bos Wars' `COPYRIGHT.txt` notes that its
content is GPL version 2 or later, but that the Bos Wars project as a whole is distributed under
GPL version 2 only while it uses the Stratagus engine. This example is therefore offered under the
same version-2-only terms so it can be combined with, or contribute to, a GPL-2.0-only Bos Wars
work without introducing a later-version requirement.

## Attribution to Bos Wars

This example is an independent browser real-time strategy game **inspired by Bos Wars**. It is not
Bos Wars, is not affiliated with or endorsed by the Bos Wars project, and does not contain Bos Wars
source code, graphics, sounds, maps, scripts or other assets. All of the example's code and art are
original: the battlefield, units and buildings are drawn at runtime from procedural geometry.

Bos Wars itself is attributed as follows by its project:

> This work, Bos Wars, is copyrighted in 2004-2023 by Tina Petersen Jensen, Francois Beerten et al.

Bos Wars is free software, distributed under the GNU General Public License version 2. The Bos Wars
copyright notice and full licensing details are available at:

- <https://codeberg.org/boswars/boswars/src/branch/master/COPYRIGHT.txt>
- <https://codeberg.org/boswars/boswars>
- <https://www.boswars.org>

The WasmGameQueue project thanks the Bos Wars contributors for the game whose mechanics and command
style inspired this example.

## Source-file notices

Hand-written source files in `examples/boswars/` carry an `SPDX-License-Identifier:
GPL-2.0-only` header (`//` or `#` depending on the language). The generated model codecs
(`model.generated.rs`, `model.generated.js`) are output of `tools/wit-model-gen`; they are covered
by the same license through this notice and through the WIT model from which they are generated.
