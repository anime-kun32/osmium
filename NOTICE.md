# osmium! licensing

Copyright (C) 2026 nmac101

osmium! is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published
by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. It comes WITHOUT ANY
WARRANTY. The full text is in [LICENSE](LICENSE).

This covers osmium!'s own code. The parts listed below have their own terms.

## Name, logo and character (additional terms, GPL section 7)

- **No trademark rights (7e).** The licence gives you no right to use the names "osmium!" and "osm!", osmium!'s logo or its
  character as the name or branding of your own version.
- **Modified versions must look different (7c).** A modified version you distribute must be clearly marked as modified, and must use
  its own name, logo and character. You may still say truthfully that it is "based on osmium!".
- **The images** in `crates/osm-render/assets/osmium-logo/` are not under the GPL: all rights reserved. You may copy and share them
  unchanged as part of osmium!'s source code or of unmodified builds of it. Replace them in a modified version you distribute.
- **Additional permission.** You may combine osmium!'s code with those images, and distribute the result as described above, even
  though the images are not under the GPL.

Changes you keep to yourself, and forks made to send changes back to osmium!, don't need to be rebranded.

## Add-on scripts

The add-ons in `addons/` and the Lua scripts built into the game (`crates/osm-render/src/extras/addons/*.lua` and the scripts
embedded in `runtime.rs` there) are examples. Use them for whatever you like, no credit needed: they are under the
[BSD Zero Clause License](addons/LICENSE) (0BSD).

## Third-party parts

| Part | Licence |
|---|---|
| `third_party/winit/` | Apache-2.0, see its `LICENSE` |
| `third_party/pipewire-sys/` | MIT, see its `LICENSE` |
| `crates/osm-render/assets/fonts/` (Liberation Sans) | SIL Open Font License 1.1, see `LiberationSans-LICENSE.txt` |
| .NET runtime (inside the Linux, macOS and Android builds) | MIT, below; its own [third-party notices](https://github.com/dotnet/runtime/blob/main/THIRD-PARTY-NOTICES.TXT) |
| Cargo dependencies | their own licences, all compatible with the GPL version 3 |

The osu!(lazer) behaviour (such as `lazer_curve.rs` and `judge_lazer.rs` in `crates/osm-beatmap/src/`, and `logo_triangles.lua`)
follows osu! and osu-framework, which are under the MIT licence, as is the .NET runtime:

> Copyright (c) 2024 ppy Pty Ltd <contact@ppy.sh>.
>
> Copyright (c) .NET Foundation and Contributors.
>
> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files
> (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge,
> publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do
> so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
> MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
> FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
> CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## osu!

osmium! is unofficial and is not affiliated with or endorsed by ppy Pty Ltd. "osu!" and its assets belong to ppy Pty Ltd, and
nothing here licenses them to you.
