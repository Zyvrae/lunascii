# lunascii

**Turn any video or photo into a live ASCII wallpaper. Tiny, fast and under 50 MB of RAM.**

![a busy room as an ASCII wallpaper](docs/previews/room.png)

Each start plays a short intro: 2–3 of six character animations, chained at random and tinted with your picture's colours.

![a chained intro: rain, decode, bloom](docs/previews/intro-chain.gif)

lunascii runs on Wayland compositors with **wlr-layer-shell**: Hyprland, Sway,
river, Wayfire, niri and others. A video or photo is converted **once** into a
small `.luna` clip. Playback then needs no decoder and no GPU, and a still
picture costs 0 % CPU once its intro has played.

## Install

### Download a release

1. Download `lunascii-0.1.0-linux-x86_64.tar.gz` from the
   [Releases page](https://github.com/Zyvrae/lunascii/releases).
2. Extract it and run it:

```bash
tar xzf lunascii-0.1.0-linux-x86_64.tar.gz
cd lunascii-0.1.0-linux-x86_64
./lunascii set ~/Pictures/wallpaper.png     # or a video: ~/Videos/waves.mp4
./lunascii-app                              # optional settings window
```

The binaries are x86_64 Linux and need glibc 2.17 or newer (any current
distro). Converting **videos** needs `ffmpeg` installed (`sudo pacman -S
ffmpeg` on Arch). Images and playback don't need it.

To keep them on your PATH:

```bash
install -Dm755 lunascii lunascii-app -t ~/.local/bin/
```

To start it with your session:

- **Hyprland**: add `exec-once = lunascii run` to `hyprland.conf`.
- **Sway**: add `exec lunascii run` to your config.

Use the full path if `~/.local/bin` isn't on your PATH.

### Build from source

You need Rust (stable) from [rustup](https://rustup.rs) or your distro.

```bash
git clone https://github.com/Zyvrae/lunascii && cd lunascii
cargo build --release
```

This builds both `target/release/lunascii` (the wallpaper and CLI) and
`target/release/lunascii-app` (the settings window). Use `cargo build
--release -p lunascii` for the wallpaper alone.

## Usage

```bash
lunascii set ~/Videos/waves.mp4   # convert and play (remembered for `run`)
lunascii look matrix              # a built-in look that needs no file
lunascii look --list              # matrix, fire, aurora, plasma, starfield, tunnel, static, glitch, scramble
lunascii run                      # play whatever was set last
lunascii stop

lunascii convert clip.mp4 -o clip.luna       # convert only (see --help for cell size, glyphs, fps…)
lunascii preview clip.luna -o out.png        # render a frame to PNG, no Wayland needed
lunascii preview clip.luna --intro rain,decode,bloom --at 0.5 -o intro.png
```

`set`, `look` and `run` detach and log to `$XDG_RUNTIME_DIR/lunascii.log`. Add
`--foreground` to stay attached. Converted clips go to `~/.local/share/lunascii/`.

### The settings app

| Library | Settings |
|---|---|
| ![library](docs/screenshots/app-library.png) | ![settings](docs/screenshots/app-settings.png) |

`lunascii-app` shows your library and the built-in looks, with a preview of
each. **Hover** a preview to play it. Change the style, glyphs, cell size,
brightness, contrast, saturation and the intro, then press **Apply** to save
and restart the wallpaper. *Add file…* converts a video or photo into your
library, or pass files on the command line: `lunascii-app ~/Pictures/room.png`.

The app is a separate process. It idles at 0 % CPU, doesn't change the
wallpaper's memory, and exits completely when you close it.

| option | |
|---|---|
| `--x11` | open through XWayland so you can **drag and drop** files onto the window |
| `--wayland` | native Wayland window (the default): sharp at fractional scales |
| `--fps` | show frame rate, frame time and upload rate in the corner |
| `--page library\|looks\|settings`, `--select NAME` | open on a page or item |

## Configuration

Everything the app changes is saved to `~/.config/lunascii/config.toml`. Every
key is optional, and only the settings you change are written. The most useful
ones:

```toml
[display]
style = "classic"          # classic (glyphs on black) | colour (tinted cell backgrounds) | mono
black = 0.15               # cells darker than this become spaces
brightness = 1.4
contrast = 1.15
saturation = 1.3
cell_width = 6             # px; for looks and new conversions
cell_height = 12

[intro]
style = "random"           # random (2–3 chained) | random-one | "rain, decode, bloom" |
                           # rain | bloom | scanline | decode | dissolve | cascade | off
length = 5.0               # seconds for the whole intro
rain_palette = "wallpaper" # or "green"
still_rescramble = false   # idle flicker on still pictures

[convert]
ramp = " .:-=+*vxzucnoQ0$8B%#@"
fps = 30.0
max_seconds = 10.0
```

## Performance

These numbers were measured **in a cloud container** (4-core Xeon @ 2.1 GHz,
headless Sway, one 1920×1080 output, default settings), not on a desktop.
Run `scripts/measure.sh <clip.luna | look:NAME>` to get numbers for your machine.

| content | RAM (RSS) | CPU (one core) |
|---|---|---|
| still picture, after the intro | 22.3 MiB | 0 % |
| 3 s video clip | 23.1 MiB | 3–4 % |
| 3 s clip, worst case (every cell changes every frame) | 27.1 MiB | 11–14 % |
| looks (matrix … tunnel) | 21.7–23.0 MiB | 2–24 % |
| 4K output at scale 2: picture / worst-case clip | 38.8 / 43.0 MiB | 0 % / 27 % |

RSS includes the two shared-memory frame buffers (16 MiB at 1080p), which the
compositor maps too. The settings app runs only while its window is open. It
measured 135–160 MiB idle at 0 % CPU, but that container used software OpenGL,
which inflates the figure; on a real GPU driver it is lower.

## Gallery

| the temple picture | v0.1 prototype (left) vs this release (right), 1:1 |
|---|---|
| ![temple](docs/previews/image.png) | ![crop](docs/previews/old-vs-new-crop.png) |

| matrix look | fire look |
|---|---|
| ![matrix](docs/previews/look-matrix.png) | ![fire](docs/previews/look-fire.png) |

<sub>The room is a procedural illustration drawn by [scripts/room.py](scripts/room.py) (CC0).
The temple is [“Red suit anime girl temple”](https://commons.wikimedia.org/wiki/File:Red_suit_anime_girl_temple.png), Wikimedia Commons, CC0.</sub>

## Known issues

- **The intro animation isn't fully smooth yet.** This is the main fix planned for v0.2.
- **Drag and drop needs `--x11`.** The windowing library can't receive dropped files on native Wayland yet. *Add file…* works everywhere.
- **GNOME isn't supported.** It has no layer-shell protocol, so there's nowhere to draw a wallpaper.
- **Noctalia:** turn off Noctalia's own wallpaper, or it covers lunascii.

## Roadmap

1. **v0.2:** smooth intros
2. Windows
3. Android
4. macOS

## How it works

The converter cover-crops each frame to the screen, samples every 6×12 px cell
in linear light, and maps its brightness to a glyph ramp. Strong outlines get
edge glyphs (`| / _ \`). It stores glyphs and colours as zstd-compressed frames,
each XOR'd against the previous one, so unchanged cells cost almost nothing.
The player rasterises the glyphs once and copies them into shared-memory
buffers. It redraws only the cells that changed, and only when the compositor
asks for a frame, so it draws nothing while the wallpaper is hidden.

## Credits

- The looks are Rust ports of algorithms from [**bas3line/ascii**](https://github.com/bas3line/ascii) (MIT). Its licence is in [THIRD_PARTY.md](THIRD_PARTY.md).
- [**JetBrains Mono**](https://github.com/JetBrains/JetBrainsMono) Bold draws the glyphs, under the SIL Open Font License 1.1 ([assets/fonts/OFL.txt](assets/fonts/OFL.txt)).
- [**Inter**](https://github.com/rsms/inter) is the settings app's UI font, under the SIL Open Font License 1.1 ([app/assets/Inter-OFL.txt](app/assets/Inter-OFL.txt)).

## License

MIT, see [LICENSE](LICENSE).
