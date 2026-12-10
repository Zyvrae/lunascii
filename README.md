# lunascii

Turn any video or photo into a live ASCII wallpaper. Tiny, fast and under 50 MB of RAM.

![a still image after the intro](docs/previews/image.png)

lunascii is a wallpaper for Wayland compositors that speak **wlr-layer-shell**
(Hyprland, Sway, river, Wayfire, …). Its design is *convert once, play
forever*: a video or photo is decoded and mapped to glyphs **once**, into a
small `.luna` clip. Playback then needs no decoder and no GPU. It decompresses one
frame at a time and blits pre-rasterised glyphs into shared-memory buffers,
redrawing only the cells that changed.

- **Convert** videos (system `ffmpeg` CLI, piped raw frames, nothing linked) or images (PNG, JPEG, WebP, BMP)
- **Play** on every monitor, HiDPI and fractional-scale aware, paced by frame callbacks (it costs nothing while hidden)
- **Intro** on every start: character rain, scramble-and-lock assemble rippling out from the centre, full ASCII, a coarse-to-fine detail sweep, then a hold with subtle re-scrambles
- **9 built-in looks** that need no file: matrix rain, doom fire, aurora, plasma, starfield, tunnel, TV static, glitch, scramble

## Install

```bash
cargo build --release
install -Dm755 target/release/lunascii ~/.local/bin/lunascii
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

lunascii convert clip.mp4 -o clip.luna --cell 8x16 --size 2560x1440 --mono
lunascii preview clip.luna --frame 30 -o out.png          # headless, no Wayland
lunascii preview look:fire --stage assemble -o intro.png  # an intro stage
```

`set`, `look` and `run` detach and log to `$XDG_RUNTIME_DIR/lunascii.log`
(add `--foreground` to stay attached). Clips made by `set` go to
`~/.local/share/lunascii/`.

**Hyprland**: add `exec-once = lunascii run` to `hyprland.conf`.
**Sway**: `exec lunascii run`.

### Convert options

| option | default | |
|---|---|---|
| `--cell WxH` | `8x16` | cell size in pixels at the target size |
| `--size WxH` | `1920x1080` | screen the clip is framed (cover-cropped) for |
| `--ramp STR` | `` .:-=+*vxzucnoQ0$8B%#@`` | glyphs, darkest to brightest |
| `--mono` | colour | glyphs only, drawn in `display.foreground` |
| `--fps N` | 30 | frame-rate cap (max 30) |
| `--max-seconds N` | 10 | length cap (max 10) |
| `--no-normalize` | normalise | don't stretch the clip's 1–99 % brightness range over the ramp |

A clip plays at any resolution. Its cells are spread over the whole output.

## Config

`~/.config/lunascii/config.toml`. Every key is optional; `set`/`look` write
the full file with defaults filled in.

```toml
[wallpaper]
current = "look:aurora"        # or a .luna path; used by `lunascii run`

[display]
cell_width = 8                 # logical px, for looks
cell_height = 16
background = "#000000"
foreground = "#c8d0c8"         # mono clips
pixel_format = "auto"          # auto | xrgb8888 | rgb565 (auto: RGB565 from ~1440p up)

[intro]
enabled = true
speed = 1.0                    # 2.0 = twice as fast
rain = 1.2                     # seconds per stage
assemble = 1.8
full = 0.5
sweep = 1.4
hold = 1.0
rescramble = 0.003             # share of glyphs re-scrambled per 0.12 s
still_rescramble = true        # keep doing it forever on still images

[convert]                      # defaults for convert/set
cell_width = 8
cell_height = 16
width = 1920
height = 1080
ramp = " .:-=+*vxzucnoQ0$8B%#@"
colour = true
fps = 30.0
max_seconds = 10.0

[look]
text = "lunascii"              # the glitch look's word
phrases = ["hello, world", "nothing is lost"]   # the scramble look
```

## How it works

**Converter.** Frames are cover-cropped to the target screen and box-filtered to one
RGB value per cell (ffmpeg does this for videos with `scale=…:flags=area`).
Each cell's brightness (luminance for mono; half luminance, half max-channel
for colour, so saturated blues don't vanish) is stretched over the clip's
1–99 % range and picked from the ramp. Colours are lifted toward full value
(a glyph covers only part of its cell) and quantised to 5 bits a channel. A
small colour drift on an unchanged glyph is held, which cuts flicker and file size.

**`.luna` format.** A tiny header (size, fps, frame count, ramp) followed by one zstd
frame per clip frame. Each frame is planar (levels, R, G, B) and XOR'd against
the previous one, so unchanged cells compress to almost nothing. A 3 s
1080p-grid colour clip is 0.3–2.7 MB.

**Renderer.** Glyph masks come from the bundled JetBrains Mono via `ab_glyph`
(block, shade and box glyphs are drawn procedurally so they tile seamlessly)
and are rasterised once per cell size. Each of the two wl_shm buffers remembers what
it shows, and only differing cells are blitted and damaged. A timer wakes at the
content's frame rate, but a surface is drawn only after its last frame
callback. If the compositor isn't showing the wallpaper, nothing is drawn.

## Performance

These are measured with `scripts/measure.sh` against headless Sway (pixman renderer) in a
4-core Intel Xeon @ 2.1 GHz container, one 1920×1080 output, release build
(binary **3.1 MiB** stripped, of which 268 KiB is the font). RSS includes the two
shared-memory buffers (16 MiB at 1080p), which the compositor maps too.
PSS is about 10 MiB lower.

| content (1920×1080) | RSS | CPU (one core) |
|---|---|---|
| still image (with re-scrambles) | 21.7 MiB | < 0.1 % |
| 3 s clip (`testsrc2`, typical motion) | 22.0 MiB | 2 % |
| 3 s clip, worst case (≈14k of 16k cells change every frame) | 24.4 MiB | 12 % |
| intro sequence (first 6 s, over the worst-case clip) | 24.3 MiB | 3 % |
| looks: matrix / glitch / scramble | 21.2–21.4 MiB | 1 % / < 0.1 % / < 0.1 % |
| looks: aurora / starfield / static | 21.3–21.5 MiB | 2 % / 4 % / 6 % |
| looks: fire / plasma / tunnel | 21.3–21.8 MiB | 8 % / 10 % / 17 % |
| **3840×2160 at scale 2 (RGB565)**: image / worst-case clip | 37.9 / 40.7 MiB | < 0.1 % / 32 % |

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
- [**JetBrains Mono**](https://github.com/JetBrains/JetBrainsMono) is bundled
  under the SIL Open Font License 1.1 ([assets/fonts/OFL.txt](assets/fonts/OFL.txt)).

## License

MIT, see [LICENSE](LICENSE).
