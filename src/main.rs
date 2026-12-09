//! saturn-art: a live, realistic Saturn in colored ASCII art.
//!
//! Usage:
//!   saturn-art [--fps N] [--speed X] [--tilt DEG] [--azimuth DEG] [--dist R]
//!   saturn-art --snapshot out.ppm [--cols N] [--rows N] [--time SECS]
//!   saturn-art --snapshot - --ascii [--cols N] [--rows N]   (text)
//!   saturn-art --snapshot - [--cols N] [--rows N] > out.ppm
//!
//! Keys while running:
//!
//! * `q` / `Esc` quit
//! * `space` pause
//! * `+` / `-` speed up / slow down
//! * `c` cycle the glyph ramp
//! * `r` reset

use std::fmt::Write as _;
use std::io::{self, BufWriter, IsTerminal, Write};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::{cursor, event, execute, terminal};

mod color;
mod config;
mod scene;

use scene::{CHARSETS, Params, V3};

const SPIN_RATE: f32 = 0.30; // radians / second, ~21 s per rotation
// Default view: rings tipped up to the right, with the sun nearly behind the
// camera so the globe stays bright and peachy.  The live camera wanders.
const BASE_TILT_DEG: f32 = 15.0;
const BASE_AZIMUTH_DEG: f32 = 10.0;
const BASE_ROLL_DEG: f32 = 12.0;
const CAMERA_DISTANCE: f32 = 6.5;
const SUN: V3 = V3::new(-0.18, 0.03, -0.983);

// ---------------------------------------------------------------------------
// options
// ---------------------------------------------------------------------------

struct Options {
    fps: u32,
    speed: f32,
    tilt_deg: f32,
    azimuth_deg: f32,
    roll_deg: f32,
    distance: f32,
    zoom: f32,
    sun: V3,
    snapshot: Option<String>,
    cast: Option<String>,
    cols: usize,
    rows: usize,
    time: f32,
    ascii: bool,
    charset: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fps: 30,
            speed: 1.0,
            tilt_deg: BASE_TILT_DEG,
            azimuth_deg: BASE_AZIMUTH_DEG,
            roll_deg: BASE_ROLL_DEG,
            distance: CAMERA_DISTANCE,
            zoom: 1.0,
            sun: SUN,
            snapshot: None,
            cast: None,
            cols: 160,
            rows: 50,
            time: 0.0,
            ascii: false,
            charset: 0,
        }
    }
}

fn finite_arg(value: String, name: &str) -> Result<f32, String> {
    let number = value.parse::<f32>().map_err(|_| format!("bad {name}"))?;
    if number.is_finite() {
        Ok(number)
    } else {
        Err(format!("bad {name}: expected a finite number"))
    }
}

fn apply_view(o: &mut Options, name: &str) -> Result<(), String> {
    match name {
        // straight-on postcard
        "classic" => {
            o.tilt_deg = 24.0;
            o.azimuth_deg = 0.0;
            o.roll_deg = 0.0;
            o.distance = 14.0;
            o.sun = V3::new(-0.45, 0.42, -0.79);
        }
        // rings sweeping diagonally across the frame
        "dramatic" => {
            o.tilt_deg = 27.0;
            o.azimuth_deg = 26.0;
            o.roll_deg = -14.0;
            o.distance = 6.0;
            o.sun = V3::new(-0.48, 0.44, -0.76);
        }
        // low, close and deep
        "closeup" => {
            o.tilt_deg = 16.0;
            o.azimuth_deg = 18.0;
            o.roll_deg = -8.0;
            o.distance = 3.9;
            o.sun = V3::new(-0.50, 0.40, -0.77);
        }
        // almost edge-on rings slicing the globe (default)
        "edge" => {
            o.tilt_deg = BASE_TILT_DEG;
            o.azimuth_deg = BASE_AZIMUTH_DEG;
            o.roll_deg = BASE_ROLL_DEG;
            o.distance = CAMERA_DISTANCE;
            o.sun = SUN;
        }
        other => return Err(format!("unknown view: {other}")),
    }
    Ok(())
}

fn parse_charset(value: &str) -> Result<usize, String> {
    CHARSETS
        .iter()
        .position(|charset| charset.name == value)
        .or_else(|| value.parse::<usize>().ok())
        .filter(|index| *index < CHARSETS.len())
        .ok_or_else(|| format!("unknown charset: {value}"))
}

fn apply_config(o: &mut Options, config: config::Config) -> Result<(), String> {
    if let Some(view) = config.view.as_deref() {
        apply_view(o, view)?;
    }
    if let Some(charset) = config.charset.as_deref() {
        o.charset = parse_charset(charset)?;
    }
    if let Some(fps) = config.fps {
        o.fps = fps;
    }
    if let Some(speed) = config.speed {
        o.speed = speed;
    }
    if let Some(tilt) = config.tilt {
        o.tilt_deg = tilt;
    }
    if let Some(azimuth) = config.azimuth {
        o.azimuth_deg = azimuth;
    }
    if let Some(roll) = config.roll {
        o.roll_deg = roll;
    }
    if let Some(distance) = config.distance {
        o.distance = distance;
    }
    if let Some(zoom) = config.zoom {
        o.zoom = zoom;
    }
    Ok(())
}

fn parse_args(args: &[String], mut o: Options) -> Result<Options, String> {
    let mut args = args.iter().cloned();

    while let Some(a) = args.next() {
        if a == "--" {
            if let Some(rest) = args.next() {
                return Err(format!("unknown argument: {rest}"));
            }
            break;
        }
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) => (k.to_string(), Some(v.to_string())),
            None => (a.clone(), None),
        };
        let reject_value = |key: &str| -> Result<(), String> {
            if inline.is_some() {
                Err(format!("{key} does not take a value"))
            } else {
                Ok(())
            }
        };
        let mut next = |name: &str| -> Result<String, String> {
            if let Some(v) = inline.clone() {
                return Ok(v);
            }
            args.next().ok_or_else(|| format!("{name} needs a value"))
        };

        match key.as_str() {
            "-h" | "--help" => {
                reject_value("--help")?;
                print_help();
                std::process::exit(0);
            }
            "-V" | "--version" => {
                reject_value("--version")?;
                println!("saturn-art {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--fps" => {
                let value: u32 = next("--fps")?.parse().map_err(|_| "bad --fps")?;
                if !(5..=120).contains(&value) {
                    return Err("--fps must be between 5 and 120".into());
                }
                o.fps = value;
            }
            "--speed" => {
                let value = finite_arg(next("--speed")?, "--speed")?;
                if !(0.05..=8.0).contains(&value) {
                    return Err("--speed must be between 0.05 and 8.0".into());
                }
                o.speed = value;
            }
            "--tilt" => {
                let value = finite_arg(next("--tilt")?, "--tilt")?;
                if !(-85.0..=85.0).contains(&value) {
                    return Err("--tilt must be between -85 and 85".into());
                }
                o.tilt_deg = value;
            }
            "--azimuth" | "--angle" => {
                let value = finite_arg(next("--azimuth")?, "--azimuth")?;
                if !(-360.0..=360.0).contains(&value) {
                    return Err("--azimuth must be between -360 and 360".into());
                }
                o.azimuth_deg = value;
            }
            "--view" => apply_view(&mut o, &next("--view")?)?,
            "--roll" => {
                let value = finite_arg(next("--roll")?, "--roll")?;
                if !(-180.0..=180.0).contains(&value) {
                    return Err("--roll must be between -180 and 180".into());
                }
                o.roll_deg = value;
            }
            "--dist" => {
                let value = finite_arg(next("--dist")?, "--dist")?;
                if !(3.6..=60.0).contains(&value) {
                    return Err("--dist must be between 3.6 and 60".into());
                }
                o.distance = value;
            }
            "--zoom" => {
                let value = finite_arg(next("--zoom")?, "--zoom")?;
                if !(0.5..=3.0).contains(&value) {
                    return Err("--zoom must be between 0.5 and 3.0".into());
                }
                o.zoom = value;
            }
            "--charset" => {
                o.charset = parse_charset(&next("--charset")?)?;
            }
            "--snapshot" => o.snapshot = Some(next("--snapshot")?),
            "--cast" => o.cast = Some(next("--cast")?),
            "--cols" => {
                let value: usize = next("--cols")?.parse().map_err(|_| "bad --cols")?;
                if !(8..=600).contains(&value) {
                    return Err("--cols must be between 8 and 600".into());
                }
                o.cols = value;
            }
            "--rows" => {
                let value: usize = next("--rows")?.parse().map_err(|_| "bad --rows")?;
                if !(6..=400).contains(&value) {
                    return Err("--rows must be between 6 and 400".into());
                }
                o.rows = value;
            }
            "--time" => {
                o.time = finite_arg(next("--time")?, "--time")?;
            }
            "--ascii" => {
                reject_value("--ascii")?;
                o.ascii = true;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if o.cast.is_some() && o.snapshot.is_some() {
        return Err("--cast and --snapshot cannot be combined".into());
    }
    if o.ascii && o.snapshot.as_deref() != Some("-") {
        return Err("--ascii requires --snapshot -".into());
    }
    Ok(o)
}

fn print_help() {
    println!(
        "\
A Rust CLI to render ray-traced Saturn

Usage
  saturn-art                              run it
  saturn-art --snapshot out.ppm           render one frame to a PPM image
  saturn-art --snapshot - --ascii         print a plain-text frame
  saturn-art --help                       this text

Options
  --view NAME      edge | classic | dramatic | closeup
  --charset NAME   glyph ramp (see Charsets)           (classic)
  --fps N          animation frame rate, 5..120       (30)
  --speed X        time multiplier                    (1.0)
  --tilt DEG       camera elevation, -85..85 deg      (15)
  --azimuth DEG    camera angle around the planet     (10)
  --roll DEG       camera roll around its axis        (12)
  --dist R         camera distance in planet radii    (6.5)
  --zoom X         framing zoom, 0.5..3.0             (1.0)
  --snapshot PATH  render a single frame and exit
  --cast PATH      write an asciinema cast of one spin and exit
  --cols N         frame width  for --snapshot/cast   (160)
  --rows N         frame height for --snapshot/cast   (50)
  --time SECS      scene time for --snapshot          (0)
  --ascii          with --snapshot -, print plain text
  -h, --help       this text
  -V, --version    print the version

Views
  edge       rings tipped up to the right, bright globe  (default)
  classic    straight-on postcard, rings open, no roll
  dramatic   angled and rolled, near rings larger
  closeup    low camera, strong perspective, rings wrap the globe

Charsets
  classic   detailed   soft   blocks   dense   dots   minimal   mixed

Keys
  q / Esc   quit            space   pause
  + / -     speed           c       cycle charset
  r         reset"
    );
}

// ---------------------------------------------------------------------------
// terminal plumbing
// ---------------------------------------------------------------------------

struct TermGuard;

impl TermGuard {
    fn enter() -> io::Result<Self> {
        execute!(io::stdout(), terminal::EnterAlternateScreen, cursor::Hide)?;
        if let Err(error) = terminal::enable_raw_mode() {
            let _ = execute!(io::stdout(), cursor::Show, terminal::LeaveAlternateScreen);
            return Err(error);
        }
        Ok(Self)
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
        default(info);
    }));
}

// ---------------------------------------------------------------------------
// live mode
// ---------------------------------------------------------------------------

/// Tiny deterministic-per-run PRNG (xorshift64*).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }
    fn unit(&mut self) -> f32 {
        self.next_u32() as f32 / u32::MAX as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

/// A camera that wanders: every few seconds it picks a new pose nearby and
/// eases toward it, with the ranges clamped to keep Saturn readable.  The
/// seed comes from the clock, so every run takes a different path.
struct Cam {
    tilt: f32,
    az: f32,
    roll: f32,
    t_tilt: f32,
    t_az: f32,
    t_roll: f32,
    next: f32,
    base_az: f32,
    base_tilt: f32,
    base_roll: f32,
}

impl Cam {
    fn new(opts: &Options, rng: &mut Rng) -> Self {
        // Begin somewhere random near the requested pose, so the very first
        // frame of every run is different while the flags still apply.
        let base_tilt = opts.tilt_deg.clamp(-85.0, 85.0);
        let base_roll = opts.roll_deg.clamp(-180.0, 180.0);
        let mut c = Self {
            tilt: (base_tilt + rng.range(-9.0, 9.0)).clamp(-85.0, 85.0),
            az: opts.azimuth_deg + rng.range(-36.0, 36.0),
            roll: (base_roll + rng.range(-12.0, 12.0)).clamp(-180.0, 180.0),
            t_tilt: 0.0,
            t_az: 0.0,
            t_roll: 0.0,
            next: 0.0,
            base_az: opts.azimuth_deg,
            base_tilt,
            base_roll,
        };
        c.t_tilt = c.tilt;
        c.t_az = c.az;
        c.t_roll = c.roll;
        c.repick(rng, 0.0);
        c
    }

    fn repick(&mut self, rng: &mut Rng, now: f32) {
        // Keep the phase around the sun and the roll moderate, whichever
        // shot is chosen.
        self.t_az = self.base_az + rng.range(-36.0, 36.0);
        self.t_roll = (self.roll + rng.range(-12.0, 12.0))
            .clamp(self.base_roll - 12.0, self.base_roll + 12.0)
            .clamp(-180.0, 180.0);

        self.t_tilt = (self.tilt + rng.range(-6.0, 6.0))
            .clamp(self.base_tilt - 9.0, self.base_tilt + 9.0)
            .clamp(-85.0, 85.0);
        self.next = now + rng.range(5.0, 10.0);
    }

    fn advance(&mut self, rng: &mut Rng, t: f32, dt: f32) {
        if t >= self.next {
            self.repick(rng, t);
        }
        let k = 1.0 - (-dt / 4.0).exp();
        self.tilt += (self.t_tilt - self.tilt) * k;
        self.az += (self.t_az - self.az) * k;
        self.roll += (self.t_roll - self.roll) * k;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorSupport {
    Mono,
    Ansi16,
    Ansi256,
    TrueColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paint {
    None,
    True(u8, u8, u8),
    Idx(u8),
    Basic(u8),
}

impl ColorSupport {
    fn detect() -> Self {
        if std::env::var_os("NO_COLOR").is_some()
            || std::env::var("CLICOLOR").ok().as_deref() == Some("0")
        {
            return Self::Mono;
        }
        let forced = std::env::var("CLICOLOR_FORCE")
            .ok()
            .is_some_and(|value| !value.is_empty() && value != "0");
        if !forced && !io::IsTerminal::is_terminal(&io::stdout()) {
            return Self::Mono;
        }
        let term = std::env::var("TERM").unwrap_or_default();
        if term == "dumb" {
            return Self::Mono;
        }
        let colorterm = std::env::var("COLORTERM").unwrap_or_default();
        if colorterm.eq_ignore_ascii_case("truecolor") || colorterm.eq_ignore_ascii_case("24bit") {
            return Self::TrueColor;
        }
        if term.contains("256color") {
            return Self::Ansi256;
        }
        Self::Ansi16
    }

    fn paint(self, cell: scene::Cell) -> Paint {
        match self {
            Self::Mono => Paint::None,
            Self::TrueColor => Paint::True(cell.r, cell.g, cell.b),
            Self::Ansi256 => Paint::Idx(nearest_256(cell.r, cell.g, cell.b)),
            Self::Ansi16 => Paint::Basic(nearest_16(cell.r, cell.g, cell.b)),
        }
    }

    fn status(self) -> Paint {
        match self {
            Self::Mono => Paint::None,
            Self::TrueColor => Paint::True(120, 120, 132),
            Self::Ansi256 => Paint::Idx(nearest_256(120, 120, 132)),
            Self::Ansi16 => Paint::Basic(90),
        }
    }
}

fn emit_paint(s: &mut String, paint: Paint) {
    match paint {
        Paint::None => {}
        Paint::True(r, g, b) => {
            let _ = write!(s, "\x1b[38;2;{r};{g};{b}m");
        }
        Paint::Idx(index) => {
            let _ = write!(s, "\x1b[38;5;{index}m");
        }
        Paint::Basic(code) => {
            let _ = write!(s, "\x1b[{code}m");
        }
    }
}

/// Nearest entry in the 6x6x6 colour cube or the 24-step grey ramp.
fn nearest_256(r: u8, g: u8, b: u8) -> u8 {
    // The cube levels are 0, 95, 135, 175, 215, 255; scaling a channel
    // linearly would pick 135 for 95, so choose the nearest level instead.
    fn level(value: u8) -> u8 {
        match value {
            0..=47 => 0,
            48..=114 => 1,
            115..=154 => 2,
            155..=194 => 3,
            195..=234 => 4,
            _ => 5,
        }
    }
    fn cube(index: u8) -> u8 {
        if index == 0 { 0 } else { 55 + 40 * index }
    }
    fn distance(r: u8, g: u8, b: u8, cr: u8, cg: u8, cb: u8) -> u32 {
        let dr = r as i32 - cr as i32;
        let dg = g as i32 - cg as i32;
        let db = b as i32 - cb as i32;
        (dr * dr + dg * dg + db * db) as u32
    }

    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube_index = 16 + 36 * ri + 6 * gi + bi;
    let cube_distance = distance(r, g, b, cube(ri), cube(gi), cube(bi));

    // The grey ramp runs from 8 to 238 in steps of 10, so its best match is
    // the mean of the three channels.
    let mean = (r as u16 + g as u16 + b as u16) / 3;
    let grey_index = ((mean.saturating_sub(8) + 5) / 10).min(23) as u8;
    let grey = 8 + 10 * grey_index;
    let grey_distance = distance(r, g, b, grey, grey, grey);

    if grey_distance < cube_distance {
        232 + grey_index
    } else {
        cube_index
    }
}

fn nearest_16(r: u8, g: u8, b: u8) -> u8 {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let mean = (r as u16 + g as u16 + b as u16) / 3;
    let bright = mean > 140;
    // Keep Saturn's butterscotch yellow instead of collapsing it to red, and
    // send near-neutral cells to the grey scale.
    let base = if max - min < 24 {
        if bright {
            37
        } else if mean > 30 {
            90
        } else {
            30
        }
    } else if r >= g && g >= b && r - b > 30 && g - b > 10 {
        33
    } else if r >= g && r >= b {
        31
    } else if g >= r && g >= b {
        32
    } else {
        34
    };
    if base >= 90 || !bright {
        base
    } else {
        base + 60
    }
}

/// Append the cells that differ from `previous` to `s`, positioning the cursor
/// once per run of changed cells. `previous` is None for a full repaint.
fn paint_changed(
    s: &mut String,
    cells: &[scene::Cell],
    cols: usize,
    rows: usize,
    support: ColorSupport,
    previous: Option<&[scene::Cell]>,
) {
    let mut last_paint = Paint::None;
    let mut cursor: Option<(usize, usize)> = None;
    for j in 0..rows {
        for i in 0..cols {
            let n = j * cols + i;
            let c = cells[n];
            let changed = match previous {
                None => true,
                Some(old) => {
                    let o = old[n];
                    o.ch != c.ch || o.r != c.r || o.g != c.g || o.b != c.b
                }
            };
            if !changed {
                continue;
            }
            if cursor != Some((i, j)) {
                let _ = write!(s, "\x1b[{};{}H", j + 1, i + 1);
            }
            if c.ch != b' ' {
                let paint = support.paint(c);
                // Reuse the current color when the next cell is within a
                // couple of levels: imperceptible, and it saves a lot of
                // escape bytes on smooth gradients.
                let close = match (last_paint, paint) {
                    (Paint::True(pr, pg, pb), Paint::True(r, g, b)) => {
                        pr.abs_diff(r) <= 2 && pg.abs_diff(g) <= 2 && pb.abs_diff(b) <= 2
                    }
                    (last, next) => last == next,
                };
                if !close {
                    emit_paint(s, paint);
                    last_paint = paint;
                }
            }
            s.push(c.ch as char);
            cursor = if i + 1 < cols { Some((i + 1, j)) } else { None };
        }
    }
}

fn run(opts: Options) -> io::Result<()> {
    install_panic_hook();
    let support = ColorSupport::detect();
    let _guard = TermGuard::enter()?;

    let mut out = BufWriter::with_capacity(1 << 19, io::stdout().lock());

    let frame_target = Duration::from_secs_f32(1.0 / opts.fps as f32);
    let mut last_start = Instant::now();

    let mut t: f32 = 0.0;
    let mut speed = opts.speed;
    let mut paused = false;
    let mut charset = opts.charset;
    let mut status: Option<(String, f32)> = None;
    let mut dims = (0usize, 0usize);
    let mut previous: Option<Vec<scene::Cell>> = None;
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x5a7);
    let mut rng = Rng::new(seed);
    let mut cam = Cam::new(&opts, &mut rng);

    'main: loop {
        let frame_start = Instant::now();
        let dt = (frame_start - last_start).as_secs_f32().min(0.1);
        last_start = frame_start;

        // --- input -------------------------------------------------------
        while event::poll(Duration::ZERO)? {
            let Event::Key(k) = event::read()? else {
                continue;
            };
            if k.kind != KeyEventKind::Press {
                continue;
            }
            let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
            match k.code {
                KeyCode::Char('q') | KeyCode::Esc => break 'main,
                KeyCode::Char('c') if ctrl => break 'main,
                KeyCode::Char(' ') => {
                    paused = !paused;
                    status = Some((if paused { "paused" } else { "resumed" }.into(), 2.5));
                }
                KeyCode::Char('+') | KeyCode::Char('=') => {
                    speed = (speed * 1.25).min(8.0);
                    status = Some((format!("speed {speed:.2}x"), 2.5));
                }
                KeyCode::Char('-') | KeyCode::Char('_') => {
                    speed = (speed / 1.25).max(0.2);
                    status = Some((format!("speed {speed:.2}x"), 2.5));
                }
                KeyCode::Char('c') | KeyCode::Char('C') => {
                    charset = (charset + 1) % CHARSETS.len();
                    status = Some((format!("charset: {}", CHARSETS[charset].name), 2.5));
                }
                KeyCode::Char('r') | KeyCode::Char('R') => {
                    t = 0.0;
                    speed = opts.speed;
                    paused = false;
                    status = Some(("reset".into(), 2.5));
                }
                _ => {}
            }
        }

        if !paused {
            let sdt = dt * speed;
            t += sdt;
            cam.advance(&mut rng, t, sdt);
        }

        let (cols, rows) = terminal::size()?;
        // The renderer clamps to a minimum size; keep the indexing in sync and
        // bound absurd pty sizes before allocating one cell per cell.
        let cols = (cols as usize).clamp(4, 1000);
        let rows = (rows as usize).clamp(3, 500);

        let p = Params {
            tilt: cam.tilt.to_radians(),
            azimuth: cam.az.to_radians(),
            roll: cam.roll.to_radians(),
            distance: opts.distance,
            zoom: opts.zoom,
            spin: t * SPIN_RATE,
            sun: opts.sun,
            time: t,
            ramp: CHARSETS[charset].ramp,
        };
        if dims != (cols, rows) {
            previous = None;
        }
        let cells = scene::render(cols, rows, &p, previous.as_deref());

        let mut s = String::with_capacity(cols * rows * 4 + 64);
        if dims != (cols, rows) {
            // New geometry: wipe whatever the previous layout left behind,
            // and make sure the cursor stays hidden after a window change.
            s.push_str("\x1b[2J");
            dims = (cols, rows);
        }
        s.push_str("\x1b[?25l");

        // Send only cells that changed.  With no star field the sky is a
        // constant black, so most of a large screen costs nothing per frame.
        paint_changed(&mut s, &cells, cols, rows, support, previous.as_deref());

        if let Some((_, left)) = &mut status {
            *left -= dt;
            if *left <= 0.0 {
                status = None;
            }
        }

        // No permanent footer: only a brief message when a key changes
        // something, drawn over the last row of sky.
        if let Some((msg, _)) = &status {
            let _ = write!(s, "\x1b[{};1H", rows);
            emit_paint(&mut s, support.status());
            let mut text = String::from(msg);
            if paused && msg != "paused" {
                text.push_str("   paused");
            }
            let mut used = 0usize;
            for ch in text.chars() {
                if used >= cols {
                    break;
                }
                s.push(ch);
                used += 1;
            }
            while used < cols {
                s.push(' ');
                used += 1;
            }
        }

        // The last row carries the fade-out status message, so repaint it
        // every frame: the message then disappears cleanly.
        let mut sent = cells;
        for i in 0..cols {
            sent[(rows - 1) * cols + i].ch = 0;
        }
        previous = Some(sent);

        s.push_str("\x1b[0m");
        out.write_all(s.as_bytes())?;
        out.flush()?;

        let spent = frame_start.elapsed();
        if spent < frame_target {
            std::thread::sleep(frame_target - spent);
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// snapshot mode (for previews / screenshots)
// ---------------------------------------------------------------------------

fn snapshot(opts: &Options) -> io::Result<()> {
    let p = Params {
        tilt: opts.tilt_deg.to_radians(),
        azimuth: opts.azimuth_deg.to_radians(),
        roll: opts.roll_deg.to_radians(),
        distance: opts.distance,
        zoom: opts.zoom,
        spin: opts.time * SPIN_RATE,
        sun: opts.sun,
        time: opts.time,
        ramp: CHARSETS[opts.charset].ramp,
    };
    let cells = scene::render(opts.cols, opts.rows, &p, None);

    if opts.ascii {
        let mut s = String::new();
        for j in 0..opts.rows {
            for i in 0..opts.cols {
                s.push(cells[j * opts.cols + i].ch as char);
            }
            s.push('\n');
        }
        let stdout = io::stdout();
        let mut out = BufWriter::new(stdout.lock());
        out.write_all(s.as_bytes())?;
        out.flush()?;
        return Ok(());
    }

    let path = opts.snapshot.as_deref().unwrap_or("saturn.ppm");

    // Each character cell becomes a 3x6 pixel block, matching the 1:2 cell
    // aspect ratio so the preview has the same shape as the terminal output.
    let (sx, sy) = (3usize, 6usize);
    let w = opts.cols * sx;
    let h = opts.rows * sy;
    let mut buf = Vec::with_capacity(w * h * 3);
    for j in 0..opts.rows {
        for _sy in 0..sy {
            for i in 0..opts.cols {
                let c = cells[j * opts.cols + i];
                for _sx in 0..sx {
                    buf.push(c.r);
                    buf.push(c.g);
                    buf.push(c.b);
                }
            }
        }
    }
    let header = format!("P6\n{} {}\n255\n", w, h);
    if path == "-" {
        let stdout = io::stdout();
        let mut f = BufWriter::new(stdout.lock());
        f.write_all(header.as_bytes())?;
        f.write_all(&buf)?;
        f.flush()?;
    } else {
        let mut f = BufWriter::new(std::fs::File::create(path)?);
        f.write_all(header.as_bytes())?;
        f.write_all(&buf)?;
        f.flush()?;
        eprintln!("wrote {path} ({w}x{h})");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// cast mode (for demos: one spin written as an asciinema v2 cast)
// ---------------------------------------------------------------------------

/// Escape text for a JSON string literal. The renderer only emits ASCII.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    for byte in text.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x00..=0x1f | 0x7f => {
                let _ = write!(out, "\\u{byte:04x}");
            }
            _ => out.push(byte as char),
        }
    }
    out
}

fn cast(opts: &Options) -> io::Result<()> {
    let path = opts.cast.as_deref().unwrap_or("demo.cast");
    // A cast is meant to become an image, so do not let a plain terminal talk
    // it out of 24-bit colour.
    let support = ColorSupport::TrueColor;

    // One rotation of the globe closes the loop.
    let spin = std::f32::consts::TAU / SPIN_RATE;
    let fps = opts.fps as f32;
    let total = (spin * fps).round().max(1.0) as u32;
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut out = BufWriter::new(std::fs::File::create(path)?);
    writeln!(
        out,
        "{{\"version\": 2, \"width\": {}, \"height\": {}, \"timestamp\": {timestamp}, \
         \"env\": {{\"TERM\": \"xterm-256color\", \"COLORTERM\": \"truecolor\"}}}}",
        opts.cols, opts.rows
    )?;

    let mut frame = String::with_capacity(opts.cols * opts.rows * 8);
    for i in 0..total {
        let t = spin * i as f32 / total as f32;
        let p = Params {
            tilt: opts.tilt_deg.to_radians(),
            azimuth: opts.azimuth_deg.to_radians(),
            roll: opts.roll_deg.to_radians(),
            distance: opts.distance,
            zoom: opts.zoom,
            spin: t * SPIN_RATE,
            sun: opts.sun,
            time: t,
            ramp: CHARSETS[opts.charset].ramp,
        };
        let cells = scene::render(opts.cols, opts.rows, &p, None);
        frame.clear();
        frame.push_str("\x1b[H");
        paint_changed(&mut frame, &cells, opts.cols, opts.rows, support, None);
        frame.push_str("\x1b[0m");
        writeln!(
            out,
            "[{:.6}, \"o\", \"{}\"]",
            i as f32 / fps,
            json_escape(&frame)
        )?;
    }
    out.flush()?;
    eprintln!("wrote {path} ({total} frames)");
    Ok(())
}

fn main() {
    sigpipe::reset();
    let mut raw = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.into_string() {
            Ok(text) => raw.push(text),
            Err(_) => {
                eprintln!("saturn-art: arguments must be valid UTF-8");
                std::process::exit(2);
            }
        }
    }

    let asks_for_help = raw
        .iter()
        .take_while(|argument| argument.as_str() != "--")
        .any(|argument| matches!(argument.as_str(), "-h" | "--help" | "-V" | "--version"));
    let cfg = if asks_for_help {
        config::Config::default()
    } else {
        config::load().unwrap_or_else(|error| {
            eprintln!("saturn-art: {error}");
            std::process::exit(1);
        })
    };
    let mut initial = Options::default();
    if let Err(error) = apply_config(&mut initial, cfg) {
        eprintln!("saturn-art: {error}");
        std::process::exit(1);
    }
    let opts = match parse_args(&raw, initial) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("saturn-art: {e}\n\ntry `saturn-art --help`");
            std::process::exit(2);
        }
    };

    let result = if opts.cast.is_some() {
        cast(&opts)
    } else if opts.snapshot.is_some() {
        snapshot(&opts)
    } else {
        if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
            eprintln!(
                "saturn-art: live mode needs a terminal on stdin and stdout; use --snapshot for a file, or --snapshot - --ascii for text"
            );
            std::process::exit(2);
        }
        run(opts)
    };

    if let Err(e) = result {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        eprintln!("saturn-art: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn quantizes_256_color_cube() {
        assert_eq!(nearest_256(0, 0, 0), 16);
        assert_eq!(nearest_256(255, 255, 255), 231);
        assert_eq!(nearest_256(255, 0, 0), 196);
        // The cube levels are 0, 95, 135, ...; a linear scale would pick 135.
        assert_eq!(nearest_256(95, 0, 0), 52);
        // An even mid grey sits exactly on the grey ramp, not the cube.
        assert_eq!(nearest_256(128, 128, 128), 244);
    }

    #[test]
    fn keeps_saturn_warm_on_sixteen_colors() {
        assert_eq!(nearest_16(0, 0, 0), 30);
        assert_eq!(nearest_16(255, 255, 255), 97);
        assert_eq!(nearest_16(255, 0, 0), 31);
        // Butterscotch must not become red.
        assert_eq!(nearest_16(245, 224, 185), 93);
        // A dark neutral limb still needs a visible grey.
        assert_eq!(nearest_16(63, 66, 76), 90);
    }

    #[test]
    fn rejects_out_of_range_values_instead_of_clamping() {
        for args in [
            vec!["--fps", "1"],
            vec!["--speed", "9"],
            vec!["--cols", "7"],
            vec!["--rows", "500"],
            vec!["--zoom", "4"],
        ] {
            let result = parse_args(&arguments(&args), Options::default());
            assert!(result.is_err(), "{args:?}");
        }
    }

    #[test]
    fn boolean_flags_reject_values() {
        for arg in ["--ascii=yes", "--help=x"] {
            let result = parse_args(&arguments(&[arg]), Options::default());
            assert!(result.is_err(), "{arg}");
        }
    }

    #[test]
    fn removed_screensaver_option_is_rejected() {
        assert!(parse_args(&arguments(&["--screensaver"]), Options::default()).is_err());
        assert!(parse_args(&arguments(&["screensaver"]), Options::default()).is_err());
    }

    #[test]
    fn cast_and_snapshot_are_mutually_exclusive() {
        let args = arguments(&["--cast", "demo.cast", "--snapshot", "out.ppm"]);
        assert!(parse_args(&args, Options::default()).is_err());
    }

    #[test]
    fn escapes_control_characters_for_the_cast() {
        assert_eq!(json_escape("\x1b[0m\""), "\\u001b[0m\\\"");
        assert_eq!(json_escape("a\nb\\c"), "a\\nb\\\\c");
    }

    #[test]
    fn rejects_non_finite_numeric_arguments() {
        for option in [
            "--speed",
            "--tilt",
            "--azimuth",
            "--roll",
            "--dist",
            "--zoom",
            "--time",
        ] {
            for value in ["NaN", "inf", "-inf"] {
                let result = parse_args(&arguments(&[option, value]), Options::default());
                assert!(result.is_err(), "{option} accepted {value}");
            }
        }
        assert!(
            parse_args(
                &arguments(&["--time", &f32::MAX.to_string()]),
                Options::default()
            )
            .is_ok()
        );
    }

    #[test]
    fn ascii_snapshots_require_stdout() {
        assert!(parse_args(&arguments(&["--ascii"]), Options::default()).is_err());
        assert!(
            parse_args(
                &arguments(&["--snapshot", "out.ppm", "--ascii"]),
                Options::default()
            )
            .is_err()
        );
        assert!(
            parse_args(
                &arguments(&["--snapshot", "-", "--ascii"]),
                Options::default()
            )
            .is_ok()
        );
    }
}
