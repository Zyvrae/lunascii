# lunascii

Turn any video or photo into a live ASCII wallpaper. Tiny, fast and under 50 MB of RAM.

![a still image after the intro](docs/previews/image.png)

<sub>Source picture: [“Red suit anime girl temple”](https://commons.wikimedia.org/wiki/File:Red_suit_anime_girl_temple.png), Wikimedia Commons, CC0.</sub>

lunascii is a wallpaper for Wayland compositors that speak **wlr-layer-shell**
(Hyprland, Sway, river, Wayfire, …). Its design is *convert once, play
forever*: a video or photo is decoded and mapped to glyphs **once**, into a
small `.luna` clip. Playback then needs no decoder and no GPU. It decompresses one
frame at a time and blits pre-rasterised glyphs into shared-memory buffers,
redrawing only the cells that changed.

- **Convert** videos (system `ffmpeg` CLI, piped raw frames, nothing linked) or images (PNG, JPEG, WebP, BMP)
- **Play** on every monitor, HiDPI and fractional-scale aware, paced by frame callbacks (it costs nothing while hidden)
- **Sharp by default**: 6×12 px cells (320×90 at 1080p), edge-aware glyphs (`| / _ \` follow outlines, Acerola-style), each cell over a darkened tint of its own colour, gamma-correct sampling, light ordered dithering and JetBrains Mono Bold scaled to fill the cell
- **Six intros**, drawn in characters and tinted with the picture's five dominant colours: palette rain, radial bloom from the brightest point, scanline decode, scramble decode, noise dissolve and glyph cascade. A random one plays on each start (or pick one, or turn them off)
- **Still pictures are fully static** after the intro: no redraws, 0 % CPU (idle flicker is opt-in)
- **9 built-in looks** that need no file: matrix rain, doom fire, aurora, plasma, starfield, tunnel, TV static, glitch, scramble
- **lunascii-app**, an optional settings window (separate process, exits when closed) with a live preview, your library, drag-and-drop import and every setting

![before and after](docs/previews/old-vs-new.png)

## Install

```bash
cargo build --release --workspace
install -Dm755 target/release/lunascii ~/.local/bin/lunascii
install -Dm755 target/release/lunascii-app ~/.local/bin/lunascii-app   # optional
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
```

`set`, `look` and `run` detach and log to `$XDG_RUNTIME_DIR/lunascii.log`
(add `--foreground` to stay attached). Clips made by `set` go to
`~/.local/share/lunascii/`.

**Hyprland**: add `exec-once = lunascii run` to `hyprland.conf`.
**Sway**: `exec lunascii run`.

### The settings app

```bash
lunascii-app                      # or: lunascii-app ~/Pictures/room.png  (imports it)
```

| Library | Looks | Settings |
|---|---|---|
| ![library](docs/screenshots/app-library.png) | ![looks](docs/screenshots/app-looks.png) | ![settings](docs/screenshots/app-settings.png) |

Drop a video or photo anywhere on the window (or use *Add file…*) to convert it
into your library; progress shows on its card. Pick a wallpaper or look and
adjust style, glyphs, cell size, brightness/contrast/saturation and the intro
while the preview updates live. **Apply** saves the config and restarts the
wallpaper. The app is a separate process: the wallpaper's memory doesn't change
while it is open, and it exits completely when closed.

On Wayland desktops that run XWayland, the window opens through X11, because
winit cannot receive dropped files on native Wayland yet. Pass `--wayland` (or
set `LUNASCII_APP_WAYLAND=1`) to open it natively without drag and drop.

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
style = "colour"               # colour (tinted cell backgrounds) | classic (black bg) | mono
tint = 0.3                     # colour style: background brightness vs the cell's colour
charset = ""                   # override a clip's glyphs: a preset name or the glyphs
brightness = 1.05
contrast = 1.15
saturation = 1.25
cell_width = 6                 # logical px, for looks
cell_height = 12
background = "#000000"
foreground = "#c8d0c8"         # mono
pixel_format = "auto"          # auto | xrgb8888 | rgb565 (auto: RGB565 from ~1440p up)

[intro]
enabled = true
style = "random"               # random | rain | bloom | scanline | decode | dissolve | cascade | off
rain_palette = "wallpaper"     # wallpaper (the picture's colours) | green
speed = 1.0                    # 2.0 = twice as fast
length = 3.0                   # seconds, for every intro but rain
rain = 0.9                     # the rain intro's stages, in seconds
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
clear, single-direction edge; those get `|`, `/`, `\`, `_` or `-` instead of a
density glyph. Source colours are stored; the player lifts them for the glyph
and darkens them for the cell background. A small colour drift on an unchanged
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
| still image (after the intro) | 22.3 MiB | 0 % (no redraws) |
| 3 s clip (`testsrc2`, typical motion) | 23.1 MiB | 4 % |
| 3 s clip, worst case (high motion, most cells change every frame) | 27.1 MiB | 11–14 % |
| looks: matrix / glitch / scramble | 21.9–22.5 MiB | 2 % / < 0.1 % / < 0.1 % |
| looks: aurora / starfield / static | 21.9–22.2 MiB | 4 % / 8 % / 7 % |
| looks: fire / plasma / tunnel | 22.1–23.0 MiB | 12 % / 14 % / 24 % |
| **3840×2160 at scale 2 (RGB565)**: image / worst-case clip | 38.8 / 43.0 MiB | 0 % / 27 % |

The settings app is a separate process and only runs while its window is open
(about 155 MiB in this container with Mesa's software OpenGL; less on a GPU driver).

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
- Preview picture: [“Red suit anime girl temple”](https://commons.wikimedia.org/wiki/File:Red_suit_anime_girl_temple.png)
  from Wikimedia Commons, dedicated to the public domain (CC0).

## License

MIT, see [LICENSE](LICENSE).
