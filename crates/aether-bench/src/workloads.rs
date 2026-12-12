//! Synthetic, fully deterministic desktop workloads.
//!
//! Every frame is a pure function of `(workload, params, frame index)`: no clocks, no
//! global RNG, no hash-map iteration. Rendering is deliberately simple (flat UI chrome,
//! an un-antialiased 8x16 pseudo-font, a smooth gradient wallpaper) — these are *synthetic*
//! traces, not captures, and results must be read with that in mind.

use aether_visual::{Frame, Rect};

/// Size and timeline of a generated trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkloadParams {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub seed: u64,
}

impl Default for WorkloadParams {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            frames: 60,
            seed: 0xAE7E_0001,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Workload {
    /// Static desktop; a clock tick and a terminal cursor blink.
    IdleDesktop,
    /// Typing shell commands; outputs scroll the terminal by whole lines.
    TerminalTyping,
    /// Smooth scroll down then back up in an editor with sticky tabs, sidebar and gutter.
    CodeEditorScroll,
    /// A window dragged diagonally across a gradient wallpaper.
    WindowDrag,
    /// Dual independently moving regions: scrolling code pane + dragged rich-color (>256) preview card.
    RichMediaMotion,
}

impl Workload {
    pub const ALL: [Workload; 4] = [
        Self::IdleDesktop,
        Self::TerminalTyping,
        Self::CodeEditorScroll,
        Self::WindowDrag,
    ];

    pub const ALL_WITH_FOVEA: [Workload; 5] = [
        Self::IdleDesktop,
        Self::TerminalTyping,
        Self::CodeEditorScroll,
        Self::WindowDrag,
        Self::RichMediaMotion,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::IdleDesktop => "idle_desktop",
            Self::TerminalTyping => "terminal_typing",
            Self::CodeEditorScroll => "code_editor_scroll",
            Self::WindowDrag => "window_drag",
            Self::RichMediaMotion => "rich_media_motion",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL_WITH_FOVEA.into_iter().find(|w| w.name() == name)
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::IdleDesktop => {
                "static desktop with two windows; panel clock ticks once, terminal cursor blinks"
            }
            Self::TerminalTyping => {
                "shell typing at one char / 3 frames; command output scrolls the terminal by whole 16 px lines"
            }
            Self::CodeEditorScroll => {
                "editor with sticky tab bar, static sidebar and status bar; 27 px/frame scroll down, pause, scroll back up"
            }
            Self::WindowDrag => {
                "file-manager window dragged by (+11, +5) px/frame over a gradient wallpaper next to a static terminal"
            }
            Self::RichMediaMotion => {
                "simultaneous scrolling code pane and dragged >256-color photographic card, settling over trailing static frames"
            }
        }
    }

    /// Renders frame `i` (0-based) of this workload.
    pub fn render(self, p: &WorkloadParams, i: u32) -> Frame {
        let mut c = Canvas::new(p.width, p.height);
        match self {
            Self::IdleDesktop => idle_desktop(&mut c, p, i),
            Self::TerminalTyping => terminal_typing(&mut c, p, i),
            Self::CodeEditorScroll => code_editor_scroll(&mut c, p, i),
            Self::WindowDrag => window_drag(&mut c, p, i),
            Self::RichMediaMotion => rich_media_motion(&mut c, p, i),
        }
        c.frame
    }
}

// ---------------------------------------------------------------------------------------
// Deterministic PRNG (SplitMix64).

#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (`n > 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

// ---------------------------------------------------------------------------------------
// Drawing.

type Rgba = [u8; 4];

const GLYPH_W: u32 = 8;
const GLYPH_H: u32 = 16;
const PANEL_H: u32 = 28;
const TITLE_H: u32 = 28;

const PANEL_BG: Rgba = [18, 18, 22, 255];
const PANEL_FG: Rgba = [220, 220, 225, 255];
const TITLE_BG: Rgba = [48, 48, 56, 255];
const TITLE_FG: Rgba = [235, 235, 240, 255];
const BORDER: Rgba = [10, 10, 12, 255];
const TERM_BG: Rgba = [28, 30, 36, 255];
const TERM_FG: Rgba = [204, 208, 214, 255];
const PROMPT_FG: Rgba = [120, 200, 120, 255];
const EDITOR_BG: Rgba = [30, 31, 38, 255];
const GUTTER_BG: Rgba = [26, 27, 33, 255];
const GUTTER_FG: Rgba = [110, 112, 124, 255];
const SIDEBAR_BG: Rgba = [36, 37, 45, 255];
const SIDEBAR_FG: Rgba = [180, 182, 190, 255];
const TABBAR_BG: Rgba = [24, 25, 31, 255];
const TAB_ACTIVE: Rgba = [30, 31, 38, 255];
const STATUS_BG: Rgba = [0, 110, 190, 255];
const STATUS_FG: Rgba = [240, 245, 250, 255];
const SCROLL_TRACK: Rgba = [34, 35, 42, 255];
const SCROLL_THUMB: Rgba = [78, 80, 92, 255];
const FILES_BG: Rgba = [242, 242, 245, 255];
const FILES_FG: Rgba = [40, 40, 48, 255];
const FILES_ALT: Rgba = [232, 234, 240, 255];

const SYNTAX: [Rgba; 6] = [
    [204, 120, 220, 255], // keyword
    [220, 220, 170, 255], // function
    [156, 220, 254, 255], // identifier
    [206, 145, 120, 255], // string
    [181, 206, 168, 255], // number
    [212, 212, 212, 255], // punctuation
];
const COMMENT_FG: Rgba = [106, 153, 85, 255];

struct Canvas {
    frame: Frame,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Self {
            frame: Frame::new(w, h, [0, 0, 0, 255]).expect("valid workload dimensions"),
        }
    }

    fn w(&self) -> u32 {
        self.frame.width()
    }

    fn h(&self) -> u32 {
        self.frame.height()
    }

    fn fill(&mut self, r: Rect, c: Rgba) {
        self.frame.fill_rect(r, c);
    }

    /// Smooth diagonal gradient; every 64x64 tile is distinct but low-entropy.
    fn wallpaper(&mut self) {
        let (w, h) = (self.w(), self.h());
        for y in 0..h {
            let g = 40 + (y * 90 / h) as u8;
            for x in 0..w {
                let r = 24 + (x * 70 / w) as u8;
                let b = 110 + ((x + y) * 60 / (w + h)) as u8;
                self.frame.set_pixel(x, y, [r, g, b, 255]);
            }
        }
    }

    /// Draws one glyph cell with `bg` and pseudo-font strokes in `fg`, clipped to `clip`.
    fn glyph(&mut self, x: i64, y: i64, ch: char, fg: Rgba, bg: Rgba, clip: Rect) {
        let code = ch as u64;
        for gy in 0..GLYPH_H {
            let bits = glyph_row(code, gy);
            for gx in 0..GLYPH_W {
                let (px, py) = (x + gx as i64, y + gy as i64);
                if px < 0 || py < 0 || !clip.contains(px as u32, py as u32) {
                    continue;
                }
                let on = bits & (1 << gx) != 0;
                self.frame
                    .set_pixel(px as u32, py as u32, if on { fg } else { bg });
            }
        }
    }

    fn text(&mut self, x: i64, y: i64, s: &str, fg: Rgba, bg: Rgba, clip: Rect) -> i64 {
        let mut cx = x;
        for ch in s.chars() {
            if cx >= clip.right() as i64 {
                break;
            }
            self.glyph(cx, y, ch, fg, bg, clip);
            cx += GLYPH_W as i64;
        }
        cx
    }

    /// Decorated window; returns the client (content) rectangle.
    fn window(&mut self, r: Rect, title: &str, bg: Rgba) -> Rect {
        let Some(r) = r.intersect(&self.frame.bounds()) else {
            return Rect::new(0, 0, 0, 0);
        };
        self.fill(r, BORDER);
        let title_rect = Rect::new(r.x + 1, r.y + 1, r.w.saturating_sub(2), TITLE_H.min(r.h));
        self.fill(title_rect, TITLE_BG);
        let tx = r.x as i64 + (r.w as i64 - (title.len() as i64 * GLYPH_W as i64)) / 2;
        self.text(tx, r.y as i64 + 7, title, TITLE_FG, TITLE_BG, title_rect);
        for (k, c) in [[230, 80, 70, 255], [230, 180, 60, 255], [90, 190, 90, 255]]
            .iter()
            .enumerate()
        {
            let bx = r.x + 10 + k as u32 * 18;
            self.fill(Rect::new(bx, r.y + 9, 11, 11), *c);
        }
        let body = Rect::new(
            r.x + 1,
            r.y + 1 + TITLE_H,
            r.w.saturating_sub(2),
            r.h.saturating_sub(TITLE_H + 2),
        );
        self.fill(body, bg);
        body
    }

    fn panel(&mut self, clock: &str) {
        let w = self.w();
        let bar = Rect::new(0, 0, w, PANEL_H.min(self.h()));
        self.fill(bar, PANEL_BG);
        self.text(12, 6, "Activities", PANEL_FG, PANEL_BG, bar);
        let cx = (w as i64 - clock.len() as i64 * GLYPH_W as i64) / 2;
        self.text(cx, 6, clock, PANEL_FG, PANEL_BG, bar);
        self.text(w as i64 - 120, 6, "en  100%", PANEL_FG, PANEL_BG, bar);
    }
}

/// 8-bit row mask of the pseudo-font: blank margins, ~40% stroke density, per-char stable.
fn glyph_row(code: u64, row: u32) -> u8 {
    if code == ' ' as u64 || !(3..13).contains(&row) {
        return 0;
    }
    let mut z =
        code.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (row as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    z ^= z >> 29;
    z = z.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^= z >> 32;
    let a = z as u8;
    let b = (z >> 8) as u8;
    ((a & b) | ((z >> 16) as u8 & 0x18)) & 0b0111_1110
}

fn scale(v: u32, num: u32, den: u32) -> u32 {
    (v as u64 * num as u64 / den as u64) as u32
}

fn clock(p: &WorkloadParams, i: u32) -> String {
    // 60 fps; the second boundary falls half way through the trace.
    let secs = 41 * 60 + 59 + (i + p.frames / 2) / 60;
    format!("Fri 10:{:02}:{:02}", (secs / 60) % 60, secs % 60)
}

fn terminal_lines(rng: &mut SplitMix64, n: usize) -> Vec<String> {
    const WORDS: [&str; 16] = [
        "drwxr-xr-x",
        "src",
        "Cargo.toml",
        "target",
        "README.md",
        "-rw-r--r--",
        "adarsh",
        "4096",
        "Dec",
        "11",
        "Compiling",
        "Finished",
        "release",
        "aether",
        "ok",
        "tests",
    ];
    (0..n)
        .map(|_| {
            let k = 3 + rng.below(7) as usize;
            (0..k)
                .map(|_| *rng.pick(&WORDS))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn draw_terminal(c: &mut Canvas, body: Rect, lines: &[String], cursor: Option<(usize, usize)>) {
    let rows = (body.h.saturating_sub(8) / GLYPH_H) as usize;
    let start = lines.len().saturating_sub(rows);
    for (r, line) in lines[start..].iter().enumerate() {
        let y = body.y as i64 + 4 + (r as u32 * GLYPH_H) as i64;
        let x0 = body.x as i64 + 6;
        if let Some(rest) = line.strip_prefix("$ ") {
            let x = c.text(x0, y, "adarsh@aether:~$ ", PROMPT_FG, TERM_BG, body);
            c.text(x, y, rest, TERM_FG, TERM_BG, body);
        } else {
            c.text(x0, y, line, TERM_FG, TERM_BG, body);
        }
    }
    if let Some((row, col)) = cursor
        && row >= start
    {
        let r = (row - start) as u32;
        let x = body.x + 6 + col as u32 * GLYPH_W;
        let y = body.y + 4 + r * GLYPH_H;
        if let Some(cell) = Rect::new(x, y, GLYPH_W, GLYPH_H).intersect(&body) {
            c.fill(cell, TERM_FG);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Workloads.

fn idle_desktop(c: &mut Canvas, p: &WorkloadParams, i: u32) {
    let (w, h) = (c.w(), c.h());
    c.wallpaper();
    c.panel(&clock(p, i));
    let mut rng = SplitMix64::new(p.seed ^ 0x1D1E);
    let files = c.window(
        Rect::new(
            scale(w, 55, 100),
            scale(h, 12, 100),
            scale(w, 38, 100),
            scale(h, 60, 100),
        ),
        "Files",
        FILES_BG,
    );
    draw_file_list(c, files, &mut rng);
    let term = c.window(
        Rect::new(
            scale(w, 5, 100),
            scale(h, 10, 100),
            scale(w, 45, 100),
            scale(h, 55, 100),
        ),
        "Terminal",
        TERM_BG,
    );
    let mut lines = terminal_lines(&mut rng, 14);
    lines.push("$ ".into());
    let blink_on = (i / 32).is_multiple_of(2);
    let prompt_cols = "adarsh@aether:~$ ".len();
    draw_terminal(
        c,
        term,
        &lines,
        blink_on.then_some((lines.len() - 1, prompt_cols)),
    );
}

fn draw_file_list(c: &mut Canvas, body: Rect, rng: &mut SplitMix64) {
    const NAMES: [&str; 12] = [
        "Documents",
        "Downloads",
        "Music",
        "Pictures",
        "Projects",
        "aether-notes.md",
        "budget.ods",
        "desqlo.tar.gz",
        "photo_0412.jpg",
        "report.pdf",
        "todo.txt",
        "Videos",
    ];
    let rows = body.h / 24;
    for r in 0..rows {
        let y = body.y + r * 24;
        let bg = if r.is_multiple_of(2) {
            FILES_BG
        } else {
            FILES_ALT
        };
        c.fill(
            Rect::new(body.x, y, body.w, 24)
                .intersect(&body)
                .unwrap_or_default(),
            bg,
        );
        let icon = Rect::new(body.x + 10, y + 5, 14, 14);
        c.fill(icon, [70 + (r * 23 % 120) as u8, 130, 200, 255]);
        let name = rng.pick(&NAMES);
        c.text(body.x as i64 + 34, y as i64 + 4, name, FILES_FG, bg, body);
        let size = format!("{} KB", 4 + rng.below(9000));
        c.text(
            body.right() as i64 - 110,
            y as i64 + 4,
            &size,
            FILES_FG,
            bg,
            body,
        );
    }
}

/// One scripted shell command: typed text and its output.
struct Command {
    text: String,
    output: Vec<String>,
}

fn terminal_typing(c: &mut Canvas, p: &WorkloadParams, i: u32) {
    const FRAMES_PER_CHAR: u32 = 3;
    const THINK_FRAMES: u32 = 5;
    const CMDS: [&str; 6] = [
        "ls -la",
        "git status",
        "cargo test -q",
        "cat Cargo.toml",
        "du -sh target",
        "grep -rn TODO src",
    ];
    let (w, h) = (c.w(), c.h());
    c.wallpaper();
    c.panel(&clock(p, 0));
    let body = c.window(
        Rect::new(
            scale(w, 8, 100),
            scale(h, 8, 100),
            scale(w, 70, 100),
            scale(h, 84, 100),
        ),
        "Terminal",
        TERM_BG,
    );
    let mut rng = SplitMix64::new(p.seed ^ 0x7E57);
    let mut lines = terminal_lines(&mut rng, 80);
    let commands: Vec<Command> = (0..64)
        .map(|_| Command {
            text: (*rng.pick(&CMDS)).to_string(),
            output: {
                let n = 2 + rng.below(9) as usize;
                terminal_lines(&mut rng, n)
            },
        })
        .collect();

    // Replay the timeline up to frame `i`.
    let mut t = 0u32;
    let mut current = String::new();
    'replay: for cmd in &commands {
        current.clear();
        for ch in cmd.text.chars() {
            if t > i {
                break 'replay;
            }
            current.push(ch);
            t += FRAMES_PER_CHAR;
        }
        t += FRAMES_PER_CHAR; // Enter
        if t > i {
            break;
        }
        lines.push(format!("$ {}", cmd.text));
        lines.extend(cmd.output.iter().cloned());
        current.clear();
        t += THINK_FRAMES;
        if t > i {
            break;
        }
    }
    lines.push(format!("$ {current}"));
    let blink_on = (i / 32).is_multiple_of(2);
    let col = "adarsh@aether:~$ ".len() + current.len();
    draw_terminal(c, body, &lines, blink_on.then_some((lines.len() - 1, col)));
}

fn code_line(rng: &mut SplitMix64) -> Vec<(String, Rgba)> {
    const KW: [&str; 8] = ["fn", "let", "pub", "impl", "match", "if", "return", "for"];
    const FN: [&str; 6] = ["encode", "apply", "touch", "insert", "detect", "render"];
    const ID: [&str; 8] = [
        "frame", "tile", "cache", "rect", "ops", "seq", "prev", "stats",
    ];
    let indent = " ".repeat(4 * rng.below(4) as usize);
    let mut out = vec![(indent, SYNTAX[5])];
    match rng.below(10) {
        0 => {}
        1 => out.push(("// verified pixel-exact before emitting".into(), COMMENT_FG)),
        _ => {
            let n = 2 + rng.below(6);
            for _ in 0..n {
                let (tok, col) = match rng.below(6) {
                    0 => (rng.pick(&KW).to_string(), SYNTAX[0]),
                    1 => (format!("{}(", rng.pick(&FN)), SYNTAX[1]),
                    2 => (format!("\"{}\"", rng.pick(&ID)), SYNTAX[3]),
                    3 => (format!("{}", rng.below(4096)), SYNTAX[4]),
                    4 => ("=".into(), SYNTAX[5]),
                    _ => (rng.pick(&ID).to_string(), SYNTAX[2]),
                };
                out.push((tok, col));
                out.push((" ".into(), SYNTAX[5]));
            }
            out.push((";".into(), SYNTAX[5]));
        }
    }
    out
}

/// Editor scroll offset (px) at frame `i`: pause, scroll down, pause, scroll back up.
pub fn editor_scroll_offset(frames: u32, i: u32) -> u32 {
    const SPEED: u32 = 27;
    let down_start = frames / 10;
    let down_end = frames * 2 / 3;
    let up_start = down_end + frames / 15;
    let down = i.clamp(down_start, down_end) - down_start;
    let up = i.max(up_start) - up_start;
    SPEED * down.saturating_sub(up)
}

fn code_editor_scroll(c: &mut Canvas, p: &WorkloadParams, i: u32) {
    const LINE_H: u32 = 18;
    const TAB_H: u32 = 32;
    const STATUS_H: u32 = 24;
    const SCROLLBAR_W: u32 = 14;
    let (w, h) = (c.w(), c.h());
    c.wallpaper();
    c.panel(&clock(p, 0));
    let win = c.window(
        Rect::new(0, PANEL_H, w, h - PANEL_H),
        "main.rs - aether - Editor",
        EDITOR_BG,
    );
    if win.is_empty() {
        return;
    }
    let sidebar_w = scale(w, 14, 100);
    let sidebar = Rect::new(win.x, win.y, sidebar_w, win.h.saturating_sub(STATUS_H));
    c.fill(sidebar, SIDEBAR_BG);
    let mut rng = SplitMix64::new(p.seed ^ 0xC0DE);
    for k in 0..sidebar.h / 22 {
        let name = format!(
            "{}{}.rs",
            ["  ", "    "][k as usize % 2],
            [
                "cache", "codec", "motion", "frame", "client", "encoder", "lib"
            ][k as usize % 7]
        );
        c.text(
            sidebar.x as i64 + 8,
            (sidebar.y + 6 + k * 22) as i64,
            &name,
            SIDEBAR_FG,
            SIDEBAR_BG,
            sidebar,
        );
    }
    let main_x = win.x + sidebar_w;
    let main_w = win.w - sidebar_w;
    let tabs = Rect::new(main_x, win.y, main_w, TAB_H);
    c.fill(tabs, TABBAR_BG);
    for (k, t) in ["main.rs", "motion.rs", "cache.rs"].iter().enumerate() {
        let tab = Rect::new(main_x + k as u32 * 130, win.y, 128, TAB_H)
            .intersect(&tabs)
            .unwrap_or_default();
        let bg = if k == 0 { TAB_ACTIVE } else { TABBAR_BG };
        c.fill(tab, bg);
        c.text(tab.x as i64 + 16, tab.y as i64 + 8, t, TITLE_FG, bg, tab);
    }
    let status = Rect::new(
        win.x,
        win.bottom().saturating_sub(STATUS_H),
        win.w,
        STATUS_H,
    );
    c.fill(status, STATUS_BG);
    c.text(
        status.x as i64 + 10,
        status.y as i64 + 4,
        "main  Rust  UTF-8  LF  Spaces: 4",
        STATUS_FG,
        STATUS_BG,
        status,
    );

    let view = Rect::new(
        main_x,
        win.y + TAB_H,
        main_w,
        win.h.saturating_sub(TAB_H + STATUS_H),
    );
    let gutter_w = 6 * GLYPH_W;
    let gutter = Rect::new(view.x, view.y, gutter_w, view.h);
    let code = Rect::new(
        view.x + gutter_w,
        view.y,
        view.w.saturating_sub(gutter_w + SCROLLBAR_W),
        view.h,
    );
    let track = Rect::new(
        view.right().saturating_sub(SCROLLBAR_W),
        view.y,
        SCROLLBAR_W,
        view.h,
    );
    c.fill(gutter, GUTTER_BG);
    c.fill(code, EDITOR_BG);
    c.fill(track, SCROLL_TRACK);

    let total_lines = 600u32;
    let doc: Vec<Vec<(String, Rgba)>> = (0..total_lines).map(|_| code_line(&mut rng)).collect();
    let off = editor_scroll_offset(p.frames, i);
    let first = off / LINE_H;
    let last = ((off + view.h) / LINE_H + 1).min(total_lines);
    for ln in first..last {
        let y = view.y as i64 + (ln * LINE_H) as i64 - off as i64 + 1;
        let num = format!("{:>5}", ln + 1);
        c.text(gutter.x as i64, y, &num, GUTTER_FG, GUTTER_BG, gutter);
        let mut x = code.x as i64 + 8;
        for (tok, col) in &doc[ln as usize] {
            x = c.text(x, y, tok, *col, EDITOR_BG, code);
        }
    }
    let doc_h = total_lines * LINE_H;
    let thumb_h = (view.h as u64 * view.h as u64 / doc_h as u64).max(20) as u32;
    let thumb_y = view.y + (off as u64 * view.h as u64 / doc_h as u64) as u32;
    c.fill(
        Rect::new(track.x + 3, thumb_y, SCROLLBAR_W - 6, thumb_h)
            .intersect(&track)
            .unwrap_or_default(),
        SCROLL_THUMB,
    );
}

/// Top-left of the dragged window at frame `i`.
pub fn drag_position(p: &WorkloadParams, i: u32) -> (u32, u32) {
    let start = p.frames / 12;
    let end = p.frames - p.frames / 12;
    let t = i.clamp(start, end) - start;
    let vx = scale(p.width, 11, 1920).max(1);
    let vy = scale(p.height, 5, 1080).max(1);
    (
        scale(p.width, 30, 100) + t * vx,
        scale(p.height, 15, 100) + t * vy,
    )
}

fn window_drag(c: &mut Canvas, p: &WorkloadParams, i: u32) {
    let (w, h) = (c.w(), c.h());
    c.wallpaper();
    c.panel(&clock(p, 0));
    let mut rng = SplitMix64::new(p.seed ^ 0xD4A6);
    let term = c.window(
        Rect::new(
            scale(w, 3, 100),
            scale(h, 55, 100),
            scale(w, 30, 100),
            scale(h, 40, 100),
        ),
        "Terminal",
        TERM_BG,
    );
    let lines = terminal_lines(&mut rng, 20);
    draw_terminal(c, term, &lines, None);
    let (x, y) = drag_position(p, i);
    let files = c.window(
        Rect::new(x, y, scale(w, 36, 100), scale(h, 44, 100)),
        "Files",
        FILES_BG,
    );
    draw_file_list(c, files, &mut rng);
}

fn rich_media_motion(c: &mut Canvas, p: &WorkloadParams, i: u32) {
    let (w, h) = (c.w(), c.h());
    c.wallpaper();
    c.panel(&clock(p, 0));

    // Settle during the last 3 frames so foveated refinement can converge to bit-exact.
    let active_limit = p.frames.saturating_sub(4).max(1);
    let step = i.min(active_limit);

    // Left half: scrolling code editor window.
    let ed_outer = Rect::new(
        scale(w, 2, 100),
        PANEL_H + 8,
        scale(w, 46, 100),
        h - PANEL_H - 16,
    );
    let ed = c.window(ed_outer, "editor.rs", EDITOR_BG);
    if !ed.is_empty() {
        let mut rng = SplitMix64::new(p.seed ^ 0xA11CE);
        let scroll_y = step * scale(h, 19, 1080).max(1);
        for line_idx in 0..(ed.h / 18 + 60) {
            let line = code_line(&mut rng);
            let py = ed.y as i64 + 6 + (line_idx as i64 * 18) - scroll_y as i64;
            if py + 16 < ed.y as i64 || py >= ed.bottom() as i64 {
                continue;
            }
            let mut x = ed.x as i64 + 10;
            for (tok, col) in &line {
                c.text(x, py, tok, *col, EDITOR_BG, ed);
                x += tok.len() as i64 * 8;
            }
        }
    }

    // Right half: dragged >256-color natural photographic preview card + moving scrubber.
    let vx = scale(w, 9, 1920).max(1);
    let vy = scale(h, 6, 1080).max(1);
    let card_x = scale(w, 52, 100) + step.min(18) * vx;
    let card_y = PANEL_H + 18 + step.min(18) * vy;
    let card_w = scale(w, 34, 100);
    let card_h = scale(h, 46, 100);
    let card = c.window(
        Rect::new(card_x, card_y, card_w, card_h),
        "Preview.png",
        TERM_BG,
    );
    if !card.is_empty() {
        let img_h = card.h.saturating_sub(14);
        for py in card.y..(card.y + img_h) {
            for px in card.x..card.right() {
                let lx = (px - card.x) as f32 / card.w.max(1) as f32;
                let ly = (py - card.y) as f32 / img_h.max(1) as f32;
                let r = (128.0 + 115.0 * (lx * 9.0 + ly * 4.0).sin()) as u8;
                let g = (128.0 + 115.0 * (ly * 11.0 - lx * 3.0).cos()) as u8;
                let b = (110.0 + 110.0 * ((lx + ly) * 7.0).sin()) as u8;
                c.frame.set_pixel(px, py, [r, g, b, 255]);
            }
        }
        // Moving video timeline scrubber along the bottom 14px of the card.
        let bar = Rect::new(card.x, card.y + img_h, card.w, card.h - img_h);
        c.fill(bar, TABBAR_BG);
        let knob_w = (bar.w * step / active_limit.max(1)).max(4);
        c.fill(
            Rect::new(bar.x, bar.y + 4, knob_w, bar.h.saturating_sub(8)),
            [59, 130, 246, 255],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendering_is_deterministic() {
        let p = WorkloadParams {
            width: 320,
            height: 200,
            frames: 12,
            seed: 7,
        };
        for wl in Workload::ALL {
            for i in [0, 5, 11] {
                assert_eq!(wl.render(&p, i), wl.render(&p, i), "{wl:?} frame {i}");
            }
        }
    }

    #[test]
    fn editor_scroll_returns_to_earlier_offsets() {
        let offs: Vec<u32> = (0..60).map(|i| editor_scroll_offset(60, i)).collect();
        assert_eq!(offs[0], 0);
        assert!(offs[40] > 0);
        let back = *offs.last().unwrap();
        assert!(back < offs[40]);
        assert!(offs[..40].contains(&back));
    }

    #[test]
    fn workloads_change_over_time() {
        let p = WorkloadParams {
            width: 640,
            height: 400,
            frames: 60,
            seed: 1,
        };
        for wl in Workload::ALL {
            assert_ne!(wl.render(&p, 0), wl.render(&p, 59), "{wl:?} is static");
        }
    }
}
