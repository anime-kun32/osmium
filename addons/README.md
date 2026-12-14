# osmium! add-ons

Add-ons are Lua 5.4 scripts that change the game: draw on any screen (menus, HUD), read input, replace the game's default images,
sounds, fonts and shaders, replace its text, add settings and buttons to the options panel, change beatmaps before a play, follow
and fail plays (mods), and run game modes of their own (rulesets).

The examples next to this file:

| Folder | What it shows |
|---|---|
| `hello/` | a button drawn on the main menu, a setting, an options button, a saved counter, a replaced string |
| `live-stats/` | a HUD panel during plays (accuracy, counts, a judgement strip) |
| `lazer-mods/` | osu!(lazer)-only mods: Mirror, Difficulty Adjust, Accuracy Challenge, Random, Cover |
| `beat-tapper/` | a ruleset (a whole game mode) |

Add-ons are an osmium! feature: with `LEGACY=1` none of them load. The browser and Wii U builds have no add-ons.

One add-on is built into the game: "osmium! branding" (id `osmium-logo`) shows osmium!'s logo in place of the osu! cookie, credits osmium!'s author in place
of the ppy logo and calls the game
"osmium!" where its text says "osu!" (not in ruleset names such as osu!mania). Text that only fits Windows ("Recycle Bin",
"Windows Explorer", "Notepad", the Windows key) gets a name that fits any system; in other languages than English most of it stays as translated. Unlike
others it starts on; switch it off in Options > Add-ons (`Addon.osmium-logo = 0`).

## Installing

Copy the add-on's folder into the `Add-ons` folder of the game's data folder (next to `Songs` and `Skins`; Options > Add-ons >
"Open Add-ons folder"). A new add-on starts **switched off**: turn it on in Options > Add-ons. "Reload add-ons" there loads every
add-on again (handy while writing one).

## Layout

```
Add-ons/
  my-addon/               the folder name is the add-on's id (letters, digits, - and _)
    addon.ini             optional: name, version, author, description, main
    main.lua              the script that runs (or the `main` named in addon.ini)
    helper.lua            require("helper") loads Lua files from the add-on's folder
    assets/               files replacing the game's default assets (see below)
    strings/              text replacing the game's strings (see below)
    data/                 the only folder the add-on can write to (created on first write)
```

`addon.ini`:

```ini
name = My add-on
version = 1.0
author = me
description = Shown as the add-on's tooltip in the options.
main = main.lua
```

## Safety

Add-ons run sandboxed. They **can't**:

- reach files outside their own folder (read) and its `data` folder (read / write), not even through symlinks;
  files are capped at 16 MiB, the `data` folder at 64 MiB;
- change the game's own files: replaced assets and strings live in memory only;
- run programs, load native libraries or C modules, use the network, or load precompiled Lua bytecode;
- use Lua's `io`, `debug` or `package` libraries, `dofile` / `loadfile`, or `os` beyond `time`, `clock`, `date` and `difftime`;
- use more than 64 MiB of memory, or run longer than 250 ms in one call (3 s while loading): they are stopped with an error;
- take the game down: an error is shown as a notification, and after 10 errors the add-on is switched off until the next start;
- submit or save scores from plays they change: a play with an add-on mod switched on, a beatmap an add-on changed, a fail an
  add-on forced, or anything an add-on drew, showed (notify / notice) or played (sound) while it ran is never submitted online and
  never kept on the local leaderboard (its replay can still be saved, see Replays). A HUD like live-stats therefore makes the plays
  it draws over unranked; add-ons that only act outside plays (menus, song select, results) don't.

Only turn on add-ons you trust anyway: an add-on can still show misleading text on screen.

## Events

`osmium.on(event, function)` registers a handler (several per event are fine).

| Event | Arguments | When |
|---|---|---|
| `load` | | every add-on has loaded |
| `unload` | | before the add-ons are reloaded |
| `frame` | `info` | every frame; the only place to draw (see below) |
| `screen` | `new, old` | the screen changed: `"menu"`, `"select"`, `"play"`, `"rank"`, `"edit"`, `"import"`, `"direct"`, `"wizard"` |
| `key` | `name` | a key was pressed (XNA names: `"A"`, `"D1"`, `"Space"`, `"Enter"`, `"Escape"`, `"F1"`, `"Left"`, `"LeftShift"`, ...) |
| `click` | `button, x, y` | `"MouseLeft"` / `"MouseRight"` was pressed at screen pixel x, y |
| `beatmap` | `map` | before a play: change `map` in place (see Beatmaps) |
| `start` | `play` | a play starts |
| `judgement` | `j` | a judgement in the running play |
| `finish` | `play, passed` | the play ended |

`info` (frame): `screen`, `time` (ms since start), `width`, `height` (pixels), `scale` (`height / 480`: one unit of stable's
640 × 480 layout), and `play` while a play runs.

`play` (also `osmium.play.info()`): `time` (song ms), `score`, `combo`, `max_combo`, `accuracy` (0–1), `hp` (0–1), `n300`, `n100`,
`n50`, `miss`, `geki`, `katu`, `mods` (stable's mod bits), `mode` (0 osu!, 1 taiko, 2 catch, 3 mania), `paused`, `failed`,
`replay`, `artist`, `title`, `version`, `creator`.

`j` (judgement): `time`, `result` (300 / 100 / 50, 0 = miss, -1 = a missed tick / slider end, 1 = another score event), `code`
(stable's raw result bits), `object` (1-based), `part` (`"circle"`, `"head"`, `"tick"`, `"repeat"`, `"end"`, `"final"`, `"spin"`,
`"catch"`), `x`, `y`, `score`, `combo`, `hp` (0–1).

The editor's test play doesn't run `beatmap` / `judgement` handlers or mods. A watched replay runs them only when it was recorded
with add-on mods, and then only the mods it recorded, with their recorded settings (see Replays).

## Drawing (`osmium.draw`, inside `frame` only)

Coordinates are screen pixels from the top-left. Add-ons draw over the screen, under the game's overlays (options, chat,
notifications) and the cursor. Colours are `"#rrggbb"` or `{r, g, b}` (0–255); alpha is 0–1.

| Function | |
|---|---|
| `rect(x, y, w, h, colour, alpha)` | a filled rectangle |
| `line(x0, y0, x1, y1, width, colour, alpha)` | |
| `circle(x, y, radius, colour, alpha)` | filled |
| `triangle(x1, y1, x2, y2, x3, y3, colour, alpha)` | filled; the quickest way to draw many |
| `polygon({x1, y1, x2, y2, ...}, colour, alpha)` | filled, convex |
| `text(s, x, y, {size, colour, alpha, align, valign, wrap})` | returns its width, height; `align` `"left"` / `"center"` / `"right"`, `valign` `"top"` / `"middle"` / `"bottom"` |
| `measure(s, size, wrap)` | a text's width, height without drawing it |
| `image(img, x, y, {w, h, rotation, origin_x, origin_y, colour, alpha, additive})` | `rotation` in radians about the origin (0–1 of the size; top-left by default) |
| `clip(x, y, w, h)` / `clip()` | limit what follows to a rectangle / stop limiting |
| `size()` | the screen's width, height |
| `playfield()` | the osu! playfield's top-left x, y and pixels per osu! pixel (osu! mode) |

Images: `osmium.image("file.png")` loads a PNG / JPEG from the add-on's folder; `osmium.builtin_image("hitcircle")` one of the game's
built-in images. Both have `:width()`, `:height()`, `:size()`. Load them once, outside `frame`.

## The logo (`osmium.logo`)

`osmium.logo.animate(function(logo) ... end)` draws something moving inside the logo (main menu, song select, the intro card of a
video export), under its ring and text. It replaces the game's own animation (Options > Graphics > Main Menu > "Animated cookie"), and runs with that option off too; with several add-ons the last one loaded wins.
`osmium.logo.animate(nil)` gives it up again.

The function draws with `osmium.draw`, but in a square `logo.size` (921.6) wide with the logo's disc in it: (0, 0) is its top-left
corner, whatever the logo's size, place or turn on screen. Shapes are cut to the logo's face, images and text aren't; `clip` does
nothing. It runs at most every 4 ms. What it leaves uncovered shows the still logo. When it returns
`false`, what it drew the last time stays on (for an animation that needn't be drawn anew that often). `logo` has:

| Field | |
|---|---|
| `size` | the square's width |
| `dt` | ms since the last call |
| `beat` | true when a beat of the music came (one a second without music) |
| `beat_level` | the music's level just before that beat (0-1) |
| `level` | the music's level now (0-1) |
| `kiai`, `playing` | kiai time; music is playing |
| `alpha` | the logo's own alpha (already applied to what you draw) |
| `mouse_x`, `mouse_y` | where the mouse is in the square while it is over the logo, else nil |
| `mouse_moved` | the cursor moved on screen since the last call (the logo's own pulsing changes `mouse_x`, `mouse_y` under a stopped cursor) |
| `osmium` | it is osmium!'s own logo, not the osu! cookie or an add-on's |
| `colour`, `light`, `dark` | the logo's colour and two shades of it, `{r, g, b}` |

`osmium.logo.triangles(options)` returns the osu! cookie's built-in animation as such a function. Options, all optional: `colour` (behind the
triangles), `light`, `dark` (each triangle is somewhere between them), `scale` (4), `amount` (1) and `speed` (1).

```lua
-- green triangles, twice as fast, with a bar that follows the music on top
local triangles = osmium.logo.triangles { colour = "#3a9d5d", light = "#63d68b", dark = "#2c8049", speed = 2 }
osmium.logo.animate(function(logo)
  triangles(logo)
  osmium.draw.rect(0, logo.size * 0.7, logo.size * logo.level, 20, "#ffffff", 0.5)
end)
```

`osmium.logo.facets(options)` returns the one of osmium!'s logo: its reflection glides over the facets, pushed on by each beat,
single facets glint, more of them the louder the music, and the mouse leaves a trail of lit facets while it moves over the logo. Options, all optional:
`light` (the light's colour), `strength` (1), `speed` (of the reflection, 1) and `glints` (how many, 1). It only fits that logo, so
choose by `logo.osmium`, as the game does:

```lua
local facets, triangles = osmium.logo.facets { light = "#ffd9a0" }, osmium.logo.triangles()
osmium.logo.animate(function(logo) return (logo.osmium and facets or triangles)(logo) end)
```

Both are themselves Lua: `logo_triangles.lua` and `logo_facets.lua` in `crates/osm-render/src/addons`, a starting point for your own. A logo
from an add-on (`menu-osu`) can be animated too if a white ring closes its face in.

## Input (`osmium.input`)

`mouse()` → x, y; `down(name)` / `pressed(name)` for keys (XNA names, as for the `key` event) and `"MouseLeft"` / `"MouseRight"`
(`pressed`: this frame); `wheel()` (notches this frame); `typed()` (text typed this frame). The game still sees the same input.

## Sounds (`osmium.sound`)

`play(name, volume)`: a skin / built-in sample by name (`"menuhit"`, `"normal-hitclap"`, `"combobreak"`, ...), or a `.wav` / `.ogg` /
`.mp3` file from the add-on's folder.

## Settings and the options panel

While loading (at the top level of `main.lua`), an add-on can put controls in Options > Add-ons, under its name:

```lua
osmium.options.checkbox { key = "enabled", label = "Do the thing", default = true, tooltip = "..." }
osmium.options.slider   { key = "size", label = "Size", min = 0, max = 100, default = 50, integer = true, suffix = "%" }
osmium.options.dropdown { key = "side", label = "Side", default = "left", options = { { "Left", "left" }, { "Right", "right" } } }
osmium.options.button   { label = "Do it now", on_click = function() ... end }
osmium.options.label    "Some text"
```

`osmium.config.get(key)` reads a value (a checkbox as a boolean, a slider as a number, a dropdown as a string);
`osmium.config.set(key, value)` writes one (also keys without a control, as a small persistent store). They are saved with the
game's settings as `Addon.<id>.<key>`.

## Files (`osmium.fs`)

`read(path)` reads a file in the add-on's folder; `read_data(path)` (nil when missing), `write_data(path, s)` and
`append_data(path, s)` work in its `data` folder. Paths are relative, with `/`.

## Replacing assets and strings

Every file in `assets/` replaces the game's default asset of the same name without its extension: `hitcircle.png`,
`hitcircle@2x.png`, `normal-hitnormal.wav`, `menuhit.ogg`, `Aller.ttf` (the UI font), `sh_Texture_fs.glsl` (a shader). Accepted:
`.png .jpg .jpeg .wav .ogg .mp3 .ttf .otf .glsl .osu`. `osmium.assets.replace(name, path)` does the same from Lua. These replace the
**default** assets: a user skin that has the same element still wins. Some assets (fonts in particular) are read once at start-up,
so replacing them needs a restart.

osmium!-only images an add-on can add: `menu-copyright-hover` (with `@2x`), the main menu's bottom-left credit while hovered. With
it, the credit (`menu-copyright`) isn't tinted on hover; instead it fades into this image (pixel by pixel), on the timing the
tint would have had. Make both images the same size; this one is shown whole, so it needs everything (not just what changes).

`strings/all.txt` (every language) and `strings/<language>.txt` (`en`, `de`, `pt`, ... as in Options > Language) hold
`Key=Text` lines replacing the game's text (the keys are stable's string names, e.g. `Options_HeaderBlurb`).
`osmium.strings.set(key, text, language)` and `osmium.strings.get(key)` do it from Lua.

### The Triangles intro

The "Triangles" intro sequence (Options > Graphics, "Intro sequence") takes these from `assets/`; what you leave out stays as it is.
"Triangles Reloaded" uses the same ones.
It plays at start-up only, so restart the game to see a change.

| File | Replaces |
| --- | --- |
| `triangles-logo-highlight.png`, `triangles-logo-background.png` | the logo that draws itself: the leading white line and the grey line under it. Grey + alpha images, square, any size (960 units on screen): the grey is *when* a pixel appears (0 first, 254 last, 255 never), the alpha how visible it is |
| `triangles-icon-osu.png`, `-icon-taiko`, `-icon-fruits`, `-icon-mania` | the four mode icons (shown at up to 120 units) |
| `triangles-font.ttf` / `.otf` | the text's font |
| `triangles-track.mp3` / `.ogg` / `.wav` | the music. The menu appears 3000 ms in |
| `triangles-map.osu` | the music's beatmap: its timing (the menu's beat, kiai) and the title shown |
| `triangles-welcome.*`, `triangles-seeya.*` | the voices: at the start when "osu! music theme" is off (the music has its own), and on exit |

Its text is the string `Intro_Triangles`, typed out in four steps parted by `|`: `Intro_Triangles=wel|come| to| osu!`. With fewer
parts the whole text is there earlier. Without `triangles-font`, letters lazer's font (Exo 2.0) doesn't have are left out.
In "Triangles Reloaded" each word (parted by spaces) slides in on its own line, at the step that has its first letters;
the text is outlined, in Aller Bold without `triangles-font`, at the size that fills the screen. It has no
mode icons: close-ups of the logo drawing itself (top left, bottom right, middle) are in their place.

## Mods (`osmium.mods`)

```lua
osmium.mods.register {
  id = "mirror", acronym = "MR", name = "Mirror", description = "Flip objects.",
  icon = "mirror.png",                 -- optional; else a badge with the acronym (up to 4 letters)
  settings = { "mirror_axis" },        -- optional: the add-on settings its replays keep (default: all of the add-on's options)
  beatmap = function(map) ... end,     -- any event name: run only while the mod is switched on
  judgement = function(j) ... end,
  frame = function(info) ... end,
}
```

A registered mod shows in the mod selection (F1 in song select), in its own "Add-ons" row under Special, and as a switch in
Options > Add-ons > Add-on mods (the two are the same setting; Reset All Mods turns add-on mods off too). Its icon is scaled to
the skin's mod icons. Song select lists the add-on mods that are on after the game's own, and the results screen shows their
icons after the game's. Its fields named like events run only while it is on; every play
with an add-on mod on is unranked (not submitted, not saved). `osmium.mods.active(id)` tells whether one of the add-on's own mods
is on. `osmium.play.fail()` fails the running play (as running out of HP does).

### Beatmaps

A `beatmap` handler gets the map as a table and changes it in place:

- `map.mode`, `map.mods`, `map.seed` (the play's random seed: a replay has the same one, so use it for anything random),
  `map.metadata`, `map.general` (read only), `map.timing_points` (read only: `time`, `beat_length`,
  `meter`, `uninherited`, `kiai`);
- `map.difficulty`: `CircleSize`, `ApproachRate`, `OverallDifficulty`, `HPDrainRate`, `SliderMultiplier`, `SliderTickRate`
  (writable);
- `map.objects`: one table per hit object with `kind` (`"circle"`, `"slider"`, `"spinner"`, `"hold"`), `x`, `y` (osu! pixels,
  512 × 384), `time`, `new_combo`, `hitsound`; sliders also `points` (`{{x, y}, ...}`, writable), `curve`, `slides`, `length`
  (writable); spinners and holds `end_time` (writable). Objects can be moved and retimed, not added or removed.

### Replays

A replay of a play with add-on mods can be saved like any other (F2 on the results screen or the fail menu, or "Save replay" in the
results dialog). Its `.osr` is written the way osu!(lazer) writes its own: version 30000019, with lazer's score info appended,
listing the game's mods (as lazer names them, plus Classic) and each add-on mod as a lazer mod:

```json
{"acronym":"MR","settings":{"osmium_addon":"lazer-mods/mirror","mirror_axis":"h"}}
```

`osmium_addon` names the add-on (its folder) and the mod; the other settings are the add-on settings the mod lists in `settings`
(all of the add-on's options when it lists none), as they were during the play. Watching the replay in osmium, or rendering it to
a video, runs exactly those add-on mods with those settings, whatever is switched on now; a replay without add-on mods runs none.
When the add-on isn't installed or turned on, the game says so before the replay starts (it may then not play back as recorded).
osu!(lazer) reads these files too; it ignores the settings it doesn't know.

Make anything random depend on `map.seed` (as the Random mod in `lazer-mods` does), or a replay won't match its play.

## Rulesets (`osmium.rulesets`)

A ruleset is a game mode of its own. Register it while loading; the player picks it in Options > Add-ons > Add-on rulesets
("Play beatmaps with"), and from then on starting a map in song select plays it with the ruleset (pick "osu!" to go back).

```lua
osmium.rulesets.register {
  id = "tapper", name = "Beat Tapper",
  start = function(map) end,               -- the beatmap table (as for `beatmap` handlers)
  update = function(time, info) return done end,  -- every frame, song time in ms (from -1500); true ends it
  draw = function(time, info) end,          -- draw with osmium.draw, over the dimmed background
  finish = function(quit) return "result text" end,  -- shown as a notification
}
```

The song plays from a 1.5 s lead-in; Esc quits; the song's end also finishes. Ruleset plays are never submitted or saved.

## Other

`osmium.log(...)` / `print(...)` write to the game's console; `osmium.notify(text, colour)` shows a notification,
`osmium.notice(text)` a centre message; `osmium.time()` is ms since start; `osmium.screen()` the current screen's name.
