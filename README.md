# lunascii

Turn any video or photo into a live ASCII wallpaper. Tiny, fast and under 50 MB of RAM.

![a busy room scene in the default Classic style](docs/previews/room.png)

![a still image after the intro](docs/previews/image.png)

<sub>Top: a cluttered room illustration drawn procedurally by [scripts/room.py](scripts/room.py) as a busy test scene (CC0, not real anime art: no CC0 anime room could be found). Bottom: [“Red suit anime girl temple”](https://commons.wikimedia.org/wiki/File:Red_suit_anime_girl_temple.png), Wikimedia Commons, CC0.</sub>

lunascii is a wallpaper for Wayland compositors that speak **wlr-layer-shell**
(Hyprland, Sway, river, Wayfire, …). Its design is *convert once, play
forever*: a video or photo is decoded and mapped to glyphs **once**, into a
small `.luna` clip. Playback then needs no decoder and no GPU. It decompresses one
frame at a time and blits pre-rasterised glyphs into shared-memory buffers,
redrawing only the cells that changed.

- **Convert** videos (system `ffmpeg` CLI, piped raw frames, nothing linked) or images (PNG, JPEG, WebP, BMP)
- **Play** on every monitor, HiDPI and fractional-scale aware, paced by frame callbacks (it costs nothing while hidden)
- **Real ASCII by default** (*Classic*): glowing glyphs on pure black. Glyphs take the source colour boosted (brightness ×1.4, saturation ×1.3); anything under 15 % luminance becomes a space, so the picture floats out of the dark. 6×12 px cells (320×90 at 1080p), density ramp `` .:-=+*vxzucnoQ0$8B%#@``, edge glyphs (`| / _ \`) only on strong contours, gamma-correct sampling and JetBrains Mono Bold scaled to fill the cell. *Colour* (tinted cell backgrounds) and *Mono* are options
- **Six intros**, drawn in characters and tinted with the picture's five dominant colours: palette rain, radial bloom from the brightest point, scanline decode, scramble decode, noise dissolve and glyph cascade. Each start chains 2–3 of them at random (e.g. rain → decode → bloom), about 5 s in all, handing over tile by tile. Or a fixed chain, a single one, or off
- **Still pictures are fully static** after the intro: no redraws, 0 % CPU (idle flicker is opt-in)
- **9 built-in looks** that need no file: matrix rain, doom fire, aurora, plasma, starfield, tunnel, TV static, glitch, scramble
- **lunascii-app**, an optional settings window (separate process, exits when closed) with a live preview, your library, drag-and-drop import and every setting

![v0.1 against the new Classic default](docs/previews/old-vs-new.png)

At 1:1 (busy room, v0.1 left, now right):

![1:1 crop](docs/previews/old-vs-new-crop.png)

| a chained intro: rain → decode → bloom, 35 % in | 70 % in |
|---|---|
| ![](docs/previews/intro-chain-35.png) | ![](docs/previews/intro-chain-70.png) |

## Build and install

```bash
cargo build --release          # builds both binaries (the workspace's default members)
```

This produces two binaries:

| binary | what it is |
|---|---|
| `target/release/lunascii` | the wallpaper player and CLI (about 3.3 MiB) |
| `target/release/lunascii-app` | the optional settings window (about 10 MiB) |

```bash
install -Dm755 target/release/lunascii ~/.local/bin/lunascii
install -Dm755 target/release/lunascii-app ~/.local/bin/lunascii-app   # optional
cargo build --release -p lunascii   # just the wallpaper, if you don't want the app
```

Rust dependencies come from crates.io. The bundled font is compiled into the
binary. Converting **videos** needs the `ffmpeg` CLI at convert time only
(`sudo pacman -S ffmpeg` on Arch). Images and playback don't need it.

## Use

```bash
lunascii set ~/Videos/waves.mp4      # convert + play (remembers it)
lunascii look matrix                 # a built-in look; `lunascii look --list`
lunascii run                         # play whatever was set last
lunascii stop

lunascii convert clip.mp4 -o clip.luna --cell 6x12 --size 2560x1440 --mono
lunascii preview clip.luna --frame 30 -o out.png                # headless, no Wayland
lunascii preview clip.luna --intro bloom --at 0.4 -o intro.png  # an intro, 40 % in
lunascii preview clip.luna --intro rain,decode,bloom --at 0.5 -o chain.png
```

`set`, `look` and `run` detach and log to `$XDG_RUNTIME_DIR/lunascii.log`
(add `--foreground` to stay attached). Clips made by `set` go to
`~/.local/share/lunascii/`.

**Hyprland**: add `exec-once = lunascii run` to `hyprland.conf`.
**Sway**: `exec lunascii run`.

### The settings app

```bash
lunascii-app                      # or: lunascii-app ~/Pictures/room.png  (imports it)
lunascii-app --fps                # with a frame-time overlay
```

| Library | Looks | Settings |
|---|---|---|
| ![library](docs/screenshots/app-library.png) | ![looks](docs/screenshots/app-looks.png) | ![settings](docs/screenshots/app-settings.png) |

Pick a wallpaper or look and adjust style, glyphs, cell size,
brightness/contrast/saturation and the intro. **Apply** saves the config and
restarts the wallpaper. The app is a separate process: the wallpaper's memory
doesn't change while it is open, and it exits completely when closed.

It is built to sit idle at 0 % CPU:

- Every preview (library cards, looks gallery, the big Settings preview) is a
  **still thumbnail**, rendered once at preview size off the UI thread and cached
  in `~/.cache/lunascii/previews/`. Nothing animates or redraws by itself.
- **Hover** a preview to play it; it stops and goes back to the still on
  mouse-out. Only one plays at a time, at preview size and at most 30 fps, and
  only changed regions are uploaded. Scenes are pre-loaded in the background,
  so the first frame is ready when the pointer arrives. Click the big preview
  to replay the intro.
- **Sliders** update the preview 100 ms after you stop moving and commit on
  release. Converting and re-rendering run on worker threads, with progress on
  the card.

| option | |
|---|---|
| `--page library\|looks\|settings` | page to open on |
| `--select NAME` | wallpaper or look to select |
| `--wayland` | native Wayland window (the default when `WAYLAND_DISPLAY` is set): sharp at fractional scales |
| `--x11` | open through XWayland instead. Needed for **drag and drop**: winit can't receive dropped files on native Wayland yet. *Add file…* works on both |
| `--fps` | overlay: frame rate, ms between frames, CPU ms per frame, texture upload rate, and the hover animation's first-frame latency |

Native Wayland is the default because it renders at the real fractional scale;
through XWayland at 1.25× the window is rendered small and upscaled (blurry).
Both ran at a steady 30 fps in testing. `LUNASCII_APP_X11=1` also selects X11.

**xkbcommon "Compose" warning.** With `LANG=C` or a locale without a Compose
table, libxkbcommon logs `xkbcommon: ERROR: couldn't find a Compose file for
locale …`. It's harmless (only dead-key compose sequences are affected), so the
app sets `XKB_LOG_LEVEL=critical` unless you set `XKB_LOG_LEVEL` yourself.

### Convert options

| option | default | |
|---|---|---|
| `--cell WxH` | `6x12` | cell size in pixels at the target size |
| `--size WxH` | `1920x1080` | screen the clip is framed (cover-cropped) for |
| `--ramp STR` | `` .:-=+*vxzucnoQ0$8B%#@`` | glyphs, darkest to brightest, or a preset: classic, simple, dense, blocks, lines, binary |
| `--dither N` | `0.6` | ordered-dither strength in ramp levels (0 = off) |
| `--mono` | colour | glyphs only, drawn in `display.foreground` |
| `--fps N` | 30 | frame-rate cap (max 30) |
| `--max-seconds N` | 10 | length cap (max 10) |
| `--no-normalize` | normalise | don't stretch the clip's 1–99 % brightness range over the ramp |

A clip plays at any resolution. Its cells are spread over the whole output.

## Config

`~/.config/lunascii/config.toml`. Every key is optional, and lunascii only
writes the settings you changed, so better defaults in new versions reach you.
(Files written by v0.1 stored every key; their old default values are ignored
on load.)

```toml
[wallpaper]
current = "look:aurora"        # or a .luna path; used by `lunascii run`

[display]
style = "classic"              # classic (glyphs on black) | colour (tinted cell backgrounds) | mono
black = 0.15                   # cells darker than this (luminance 0–1) become spaces
tint = 0.3                     # colour style only: background brightness vs the cell's colour
charset = ""                   # override a clip's glyphs: a preset name or the glyphs
brightness = 1.4               # glyph colour boost
contrast = 1.15
saturation = 1.3
cell_width = 6                 # logical px, for looks
cell_height = 12
background = "#000000"
foreground = "#c8d0c8"         # mono
pixel_format = "auto"          # auto | xrgb8888 | rgb565 (auto: RGB565 from ~1440p up)

[intro]
enabled = true
style = "random"               # random: 2–3 different intros chained, new every start
                               # random-one: one random intro
                               # a fixed chain: "rain, decode, bloom"
                               # one kind: rain | bloom | scanline | decode | dissolve | cascade
                               # off
length = 5.0                   # seconds for the whole intro (a chain shares it)
rain_palette = "wallpaper"     # wallpaper (the picture's colours) | green
speed = 1.0                    # 2.0 = twice as fast
rain = 0.9                     # the rain intro's own stages, in seconds (stretched to fit)
assemble = 1.2
full = 0.25
sweep = 0.8
hold = 0.3
still_rescramble = false       # idle flicker on still pictures (redraws forever)
rescramble = 0.003             # share of glyphs re-scrambled per 0.12 s while flickering

[convert]                      # defaults for convert/set
cell_width = 6
cell_height = 12
width = 1920
height = 1080
ramp = " .:-=+*vxzucnoQ0$8B%#@"
dither = 0.6
colour = true
fps = 30.0
max_seconds = 10.0

[look]
text = "lunascii"              # the glitch look's word
phrases = ["hello, world", "nothing is lost"]   # the scramble look
```

## How it works

**Converter.** Frames are cover-cropped to the target screen and reduced to a
3×6 grid of samples per cell, averaged in linear light (gamma-correct). Each
cell's brightness (luminance for mono; half luminance, half max-channel for
colour, so saturated blues don't vanish) is stretched over the clip's 1–99 %
range, nudged by a 4×4 Bayer dither and picked from the ramp. A Sobel filter
over the samples and a per-cell structure tensor find cells that sit on a
strong, single-direction edge (a high threshold, so busy textures keep density
glyphs); those get `|`, `/`, `\`, `_` or `-`. Source colours are stored. The
player boosts them for the glyph, turns cells under the black level into spaces
and, in the Colour style only, darkens them for a cell background. A small colour drift on an unchanged
glyph is held, which cuts flicker and file size.

**`.luna` format.** A tiny header (size, fps, frame count, ramp, edge glyphs) followed by one zstd
frame per clip frame. Each frame is planar (levels, R, G, B) and XOR'd against
the previous one, so unchanged cells compress to almost nothing. A 3 s
1080p-grid colour clip is 0.3–2.7 MB.

**Renderer.** Glyph masks come from the bundled JetBrains Mono Bold via `ab_glyph`, scaled so ASCII fills the cell
(block, shade and box glyphs are drawn procedurally so they tile seamlessly)
and are rasterised once per cell size. Each of the two wl_shm buffers remembers what
it shows, and only differing cells are blitted and damaged. A timer wakes at the
content's frame rate, but a surface is drawn only after its last frame
callback. If the compositor isn't showing the wallpaper, nothing is drawn. Once
a still picture's intro ends, the timer sleeps and nothing is redrawn.

## Performance

These are measured with `scripts/measure.sh` against headless Sway (pixman renderer) in a
4-core Intel Xeon @ 2.1 GHz container, one 1920×1080 output, default config
(6×12 cells = 320×90 grid), release build (binary **3.3 MiB** stripped, of which
about 270 KiB is the font). RSS includes the two shared-memory buffers (16 MiB
at 1080p), which the compositor maps too. PSS is about 10 MiB lower.

| content (1920×1080, 320×90 cells) | RSS | CPU (one core) |
|---|---|---|
| still image (after the intro): busy room / temple | 22.3 / 22.4 MiB | 0 % (no redraws) |
| 3 s clip (`testsrc2`, typical motion) | 23.1 MiB | 3–4 % |
| 3 s clip, worst case (high motion, most cells change every frame) | 27.1 MiB | 11–14 % |
| looks: matrix / glitch / scramble | 21.9–22.5 MiB | 2 % / < 0.1 % / < 0.1 % |
| looks: aurora / starfield / static | 21.9–22.2 MiB | 4 % / 8 % / 7 % |
| looks: fire / plasma / tunnel | 22.1–23.0 MiB | 12 % / 14 % / 24 % |
| **3840×2160 at scale 2 (RGB565)**: image / worst-case clip | 38.8 / 43.0 MiB | 0 % / 27 % |

The settings app is a separate process and only runs while its window is open.
In this container it uses Mesa's software OpenGL (llvmpipe), which inflates both
its CPU and memory; on a GPU driver both are lower:

| settings app (1920×1080 window, llvmpipe) | CPU (all threads) | RSS |
|---|---|---|
| idle (pointer resting anywhere, including on a preview after mouse-out) | 0 % | 135–160 MiB |
| hovering a look card (20 fps) | ~105 % (app threads ~9 %, rest is llvmpipe) | ~165 MiB |
| hovering the big preview with a full-motion clip (30 fps, worst case) | 145–165 % | 177–193 MiB |
| dragging a slider | ~255 % (app threads ~28 %) | plateaus at ~210 MiB |

Set `LUNASCII_STATS=1` to have a running instance log its frame rate and cells
redrawn per frame every 5 s. To measure on your own machine:

```bash
scripts/measure.sh ~/.local/share/lunascii/waves.luna   # or look:plasma
```

## Credits

- The looks are Rust ports of algorithms from
  [**bas3line/ascii**](https://github.com/bas3line/ascii) (MIT). Thank you!
  None of its logo, brand or company pieces or icon sets are included. Its
  licence is in [THIRD_PARTY.md](THIRD_PARTY.md).
- [**JetBrains Mono**](https://github.com/JetBrains/JetBrainsMono) Bold is bundled
  under the SIL Open Font License 1.1 ([assets/fonts/OFL.txt](assets/fonts/OFL.txt)).
- [**Inter**](https://github.com/rsms/inter) is bundled in the settings app
  under the SIL Open Font License 1.1 ([app/assets/Inter-OFL.txt](app/assets/Inter-OFL.txt)).
- The busy room scene is drawn by [scripts/room.py](scripts/room.py) for this project (CC0).
- Preview picture: [“Red suit anime girl temple”](https://commons.wikimedia.org/wiki/File:Red_suit_anime_girl_temple.png)
  from Wikimedia Commons, dedicated to the public domain (CC0).

## License

MIT, see [LICENSE](LICENSE).
