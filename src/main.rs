//! lunascii: turn any video or photo into a live ASCII wallpaper.

use clap::{Args, Parser, Subcommand};
use lunascii::config::{self, Config};
use lunascii::scene::Spec;
use lunascii::{convert, daemon, glyphs, intro, looks, preview, wayland};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "lunascii", version, about = "Turn any video or photo into a live ASCII wallpaper (Wayland, wlr-layer-shell).")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Convert a video or image into a .luna clip
    Convert {
        input: PathBuf,
        /// Output file (default: <input stem>.luna next to the input)
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        conv: ConvertArgs,
    },
    /// Play a clip or look as the wallpaper (default: the last one set)
    Run {
        /// A .luna clip, or look:<name>
        what: Option<String>,
        /// Stay in the foreground instead of detaching
        #[arg(long)]
        foreground: bool,
    },
    /// Convert a video or image and make it the wallpaper
    Set {
        input: PathBuf,
        #[arg(long)]
        foreground: bool,
        #[command(flatten)]
        conv: ConvertArgs,
    },
    /// Play one of the built-in looks (no input file needed)
    Look {
        /// matrix, fire, aurora, plasma, starfield, tunnel, static, glitch, scramble
        name: Option<String>,
        /// List the looks
        #[arg(long)]
        list: bool,
        #[arg(long)]
        foreground: bool,
    },
    /// Stop the running wallpaper
    Stop,
    /// Render one frame to a PNG without Wayland
    Preview {
        /// A .luna clip, or a look name
        what: String,
        /// Content frame to render (counted after the intro)
        #[arg(long, default_value_t = 0)]
        frame: u32,
        /// Render an intro: rain, bloom, scanline, decode, dissolve, cascade,
        /// a chain such as rain,decode,bloom, or random
        #[arg(long)]
        intro: Option<String>,
        /// How far into the intro to render, 0 to 1
        #[arg(long, default_value_t = 0.5)]
        at: f32,
        /// Render the timeline at this many seconds since start (intro included)
        #[arg(long)]
        time: Option<f32>,
        #[arg(short, long, default_value = "preview.png")]
        output: PathBuf,
        #[arg(long, default_value_t = 1920)]
        width: u32,
        #[arg(long, default_value_t = 1080)]
        height: u32,
    },
}

#[derive(Args, Clone, Default)]
struct ConvertArgs {
    /// Cell size in pixels, WxH (default 6x12)
    #[arg(long)]
    cell: Option<String>,
    /// Screen size to frame the clip for, WxH (default 1920x1080)
    #[arg(long)]
    size: Option<String>,
    /// Glyph ramp, darkest to brightest
    #[arg(long)]
    ramp: Option<String>,
    /// Store glyphs only, drawn in the configured foreground colour
    #[arg(long)]
    mono: bool,
    /// Frame-rate cap (at most 30)
    #[arg(long)]
    fps: Option<f32>,
    /// Seconds of video to keep (at most 10)
    #[arg(long)]
    max_seconds: Option<f32>,
    /// Don't stretch the clip's brightness range over the ramp
    #[arg(long)]
    no_normalize: bool,
    /// Ordered-dither strength in ramp levels (default 0.6, 0 = off)
    #[arg(long)]
    dither: Option<f32>,
}

fn parse_wxh(s: &str) -> Result<(u32, u32), String> {
    let (a, b) = s.split_once(['x', 'X']).ok_or_else(|| format!("{s}: expected WxH"))?;
    let w = a.trim().parse().map_err(|_| format!("{s}: bad width"))?;
    let h = b.trim().parse().map_err(|_| format!("{s}: bad height"))?;
    if w == 0 || h == 0 {
        return Err(format!("{s}: sizes must be positive"));
    }
    Ok((w, h))
}

fn options(cfg: &Config, a: &ConvertArgs) -> Result<convert::Options, String> {
    let mut o = cfg.convert.options();
    if let Some(r) = glyphs::preset(&o.ramp) {
        o.ramp = r.into();
    }
    if let Some(c) = &a.cell {
        (o.cell_w, o.cell_h) = parse_wxh(c)?;
    }
    if let Some(s) = &a.size {
        (o.target_w, o.target_h) = parse_wxh(s)?;
    }
    if let Some(r) = &a.ramp {
        o.ramp = glyphs::preset(r).map_or_else(|| r.clone(), String::from);
    }
    glyphs::parse_ramp(&o.ramp)?;
    if a.mono {
        o.colour = false;
    }
    if let Some(f) = a.fps {
        if f.is_nan() || f <= 0.0 {
            return Err("--fps must be positive".into());
        }
        o.fps = f.min(convert::MAX_FPS);
    }
    if let Some(m) = a.max_seconds {
        if m.is_nan() || m <= 0.0 {
            return Err("--max-seconds must be positive".into());
        }
        o.max_secs = m.min(convert::MAX_SECS);
    }
    if a.no_normalize {
        o.normalize = false;
    }
    if let Some(d) = a.dither {
        if !(0.0..=2.0).contains(&d) {
            return Err("--dither must be between 0 and 2".into());
        }
        o.dither = d;
    }
    Ok(o)
}

fn do_convert(input: &Path, output: &Path, o: &convert::Options) -> Result<(), String> {
    let h = convert::convert(input, output, o).map_err(|e| format!("{}: {e}", input.display()))?;
    let size = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    eprintln!(
        "wrote {}: {}x{} cells, {} frame{} at {:.2} fps, {}, {:.1} KiB",
        output.display(),
        h.cols,
        h.rows,
        h.frames,
        if h.frames == 1 { "" } else { "s" },
        h.fps,
        if h.colour { "colour" } else { "mono" },
        size as f64 / 1024.0
    );
    Ok(())
}

fn play(what: &Spec, foreground: bool, cfg: Config) -> Result<(), String> {
    if foreground {
        daemon::stop();
        daemon::write_pid();
        let r = wayland::run(what.clone(), cfg);
        let _ = std::fs::remove_file(daemon::pid_path());
        r
    } else {
        let pid = daemon::spawn(&what.to_config_string())?;
        eprintln!("lunascii is playing {} (pid {pid}); `lunascii stop` stops it", what.to_config_string());
        Ok(())
    }
}

fn remember(cfg: &mut Config, spec: &Spec) -> Result<(), String> {
    cfg.wallpaper.current = Some(spec.to_config_string());
    cfg.save()
}

fn main_inner() -> Result<(), String> {
    let cli = Cli::parse();
    let mut cfg = Config::load()?;
    match cli.cmd {
        Cmd::Convert { input, output, conv } => {
            let o = options(&cfg, &conv)?;
            let out = output.unwrap_or_else(|| input.with_extension("luna"));
            do_convert(&input, &out, &o)
        }
        Cmd::Run { what, foreground } => {
            let what = what
                .or_else(|| cfg.wallpaper.current.clone())
                .ok_or("nothing to play yet: try `lunascii set <file>` or `lunascii look matrix`")?;
            let spec = Spec::parse(&what)?;
            play(&spec, foreground, cfg)
        }
        Cmd::Set { input, foreground, conv } => {
            let spec = if input.extension().is_some_and(|e| e == "luna") {
                Spec::Clip(std::fs::canonicalize(&input).map_err(|e| format!("{}: {e}", input.display()))?)
            } else {
                let o = options(&cfg, &conv)?;
                let dir = config::data_dir();
                std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("wallpaper");
                let out = dir.join(format!("{stem}.luna"));
                do_convert(&input, &out, &o)?;
                Spec::Clip(out)
            };
            remember(&mut cfg, &spec)?;
            play(&spec, foreground, cfg)
        }
        Cmd::Look { name, list, foreground } => {
            if list || name.is_none() {
                for (n, aliases, about) in looks::LOOKS {
                    let al = if aliases.is_empty() { String::new() } else { format!(" ({})", aliases.join(", ")) };
                    println!("{n:<10} {about}{al}");
                }
                return Ok(());
            }
            let n = name.unwrap();
            let spec = Spec::Look(looks::canonical(&n).ok_or_else(|| format!("unknown look {n:?}; see `lunascii look --list`"))?);
            remember(&mut cfg, &spec)?;
            play(&spec, foreground, cfg)
        }
        Cmd::Stop => {
            if !daemon::stop() {
                eprintln!("lunascii isn't running");
            }
            Ok(())
        }
        Cmd::Preview { what, frame, intro, at, time, output, width, height } => {
            let spec = Spec::parse(&what)?;
            let intro = match intro.as_deref() {
                None => None,
                Some(s) => {
                    let words: Vec<&str> = s.split([',', ' ', '>']).filter(|w| !w.is_empty()).collect();
                    let special = matches!(s.trim(), "random" | "random-one" | "single");
                    if !special && (words.is_empty() || words.iter().any(|w| intro::Kind::parse(w).is_none())) {
                        return Err(format!("unknown intro {s:?} (random, random-one, or a list of: {})", intro::KINDS.join(", ")));
                    }
                    Some(s.to_string())
                }
            };
            if !(0.0..=1.0).contains(&at) {
                return Err("--at must be between 0 and 1".into());
            }
            if width < 16 || height < 16 || width > 16384 || height > 16384 {
                return Err("preview size must be between 16 and 16384 pixels".into());
            }
            let o = preview::PreviewOptions { width, height, frame, intro: intro.map(|k| (k, at)), time };
            preview::write(&spec, &cfg, &o, &output)?;
            eprintln!("wrote {}", output.display());
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    match main_inner() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lunascii: {e}");
            ExitCode::FAILURE
        }
    }
}
