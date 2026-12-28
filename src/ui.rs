//! Console : couleurs de la charte Resolume (gris sombres, accent turquoise),
//! animation d'ouverture (l'œil de l'icône en demi-blocs couleur) et logs.
//! Si la sortie n'est pas une console (redirection), tout passe en texte brut.

use crate::icon::{self, EyeParams};
use std::ffi::c_void;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// ───────────────────────────── Charte ─────────────────────────────

type Rgb = [u8; 3];
const BG: Rgb = [20, 20, 20];
const PANEL: Rgb = [42, 42, 42];
const TEXT: Rgb = [196, 196, 196];
const BRIGHT: Rgb = [235, 235, 235];
const DIM: Rgb = [130, 130, 130];
const FAINT: Rgb = [78, 78, 78];
const ACCENT: Rgb = [64, 210, 195];
const ACCENT_DIM: Rgb = [28, 98, 92];
const AMBER: Rgb = [240, 170, 60];
const RED: Rgb = [230, 85, 85];

fn fg(c: Rgb) -> String {
    format!("\x1b[38;2;{};{};{}m", c[0], c[1], c[2])
}
fn bg(c: Rgb) -> String {
    format!("\x1b[48;2;{};{};{}m", c[0], c[1], c[2])
}
fn to_rgb(c: [f32; 3]) -> Rgb {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}
fn to_f(c: Rgb) -> [f32; 3] {
    c.map(|v| v as f32 / 255.0)
}

// ───────────────────────────── Win32 ─────────────────────────────

#[repr(C)]
#[derive(Default)]
struct Csbi {
    size: [i16; 2],
    cursor: [i16; 2],
    attr: u16,
    window: [i16; 4], // gauche, haut, droite, bas
    max: [i16; 2],
}

#[repr(C)]
#[derive(Default)]
struct SystemTimeW {
    y: u16,
    mo: u16,
    dow: u16,
    d: u16,
    h: u16,
    mi: u16,
    s: u16,
    ms: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(n: u32) -> *mut c_void;
    fn GetConsoleMode(h: *mut c_void, mode: *mut u32) -> i32;
    fn SetConsoleMode(h: *mut c_void, mode: u32) -> i32;
    fn GetConsoleScreenBufferInfo(h: *mut c_void, info: *mut Csbi) -> i32;
    fn SetConsoleTitleW(title: *const u16) -> i32;
    fn SetConsoleCtrlHandler(f: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
    fn GetLocalTime(st: *mut SystemTimeW);
    fn GetLargestConsoleWindowSize(h: *mut c_void) -> u32;
    fn SetConsoleScreenBufferSize(h: *mut c_void, size: u32) -> i32;
    fn SetConsoleWindowInfo(h: *mut c_void, absolute: i32, rect: *const [i16; 4]) -> i32;
    fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    fn ReadConsoleInputW(h: *mut c_void, buf: *mut InputRecord, n: u32, read: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputRecord {
    kind: u16,
    _pad: u16,
    key_down: i32,
    repeat: u16,
    vk: u16,
    scan: u16,
    ch: u16,
    ctrl: u32,
}

const STD_INPUT_HANDLE: u32 = -10i32 as u32;
const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;

/// Demande au terminal ses capacités (DA1) : « 4 » dans la réponse = images Sixel.
fn terminal_has_sixel() -> bool {
    let h = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let mut old = 0u32;
    if unsafe { GetConsoleMode(h, &mut old) } == 0 {
        return false;
    }
    unsafe { SetConsoleMode(h, ENABLE_VIRTUAL_TERMINAL_INPUT) };
    out("\x1b[c");
    let start = Instant::now();
    let mut reply = String::new();
    while start.elapsed() < Duration::from_millis(400) && !reply.ends_with('c') {
        let left = 400u32.saturating_sub(start.elapsed().as_millis() as u32);
        if unsafe { WaitForSingleObject(h, left) } != 0 {
            break;
        }
        let mut buf = [InputRecord::default(); 64];
        let mut n = 0u32;
        if unsafe { ReadConsoleInputW(h, buf.as_mut_ptr(), 64, &mut n) } == 0 {
            break;
        }
        for r in &buf[..n as usize] {
            if r.kind == 1 && r.key_down != 0 && r.ch != 0 {
                if let Some(c) = char::from_u32(r.ch as u32) {
                    reply.push(c);
                }
            }
        }
    }
    unsafe { SetConsoleMode(h, old) };
    let params = reply.trim_start_matches('\x1b').trim_start_matches("[?").trim_end_matches('c');
    params.split(';').any(|p| p == "4")
}

const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

static FANCY: AtomicBool = AtomicBool::new(false);

fn fancy() -> bool {
    FANCY.load(Ordering::Relaxed)
}

fn out(s: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(s.as_bytes());
    let _ = o.flush();
}

fn console_size() -> (usize, usize) {
    let mut i = Csbi::default();
    let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut i) } != 0;
    if !ok {
        return (100, 30);
    }
    let w = (i.window[2] - i.window[0] + 1).max(40) as usize;
    let h = (i.window[3] - i.window[1] + 1).max(10) as usize;
    (w, h)
}

extern "system" fn on_exit(_: u32) -> i32 {
    out("\x1b[0m\x1b[?25h\n");
    0 // laisse Windows fermer le programme
}

/// Agrandit la fenêtre de la console (conhost) pour un œil en plus haute résolution.
/// Sans effet dans Windows Terminal, qui gère lui-même la taille.
fn enlarge_window() {
    let h = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let mut i = Csbi::default();
    if unsafe { GetConsoleScreenBufferInfo(h, &mut i) } == 0 {
        return;
    }
    let largest = unsafe { GetLargestConsoleWindowSize(h) };
    let (max_w, max_h) = ((largest & 0xffff) as i16, (largest >> 16) as i16);
    if max_w <= 0 || max_h <= 0 {
        return;
    }
    let cur_w = i.window[2] - i.window[0] + 1;
    let cur_h = i.window[3] - i.window[1] + 1;
    let w = cur_w.max(120).min(max_w);
    let hh = cur_h.max(54).min(max_h - 2);
    if w == cur_w && hh == cur_h {
        return;
    }
    let buf_w = i.size[0].max(w);
    let buf_h = i.size[1].max(hh);
    unsafe {
        SetConsoleScreenBufferSize(h, (buf_w as u16 as u32) | ((buf_h as u16 as u32) << 16));
        let rect = [0i16, i.window[1], w - 1, i.window[1] + hh - 1];
        SetConsoleWindowInfo(h, 1, &rect);
    }
}

/// Prépare la console : titre, couleurs, curseur caché.
pub fn init() {
    let title: Vec<u16> = "Resolume AutoSave".encode_utf16().chain(Some(0)).collect();
    unsafe { SetConsoleTitleW(title.as_ptr()) };
    let h = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let mut mode = 0u32;
    if unsafe { GetConsoleMode(h, &mut mode) } == 0 {
        return; // pas une console
    }
    if unsafe { SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) } == 0 {
        return; // console trop ancienne pour les couleurs 24 bits
    }
    FANCY.store(true, Ordering::Relaxed);
    enlarge_window();
    unsafe { SetConsoleCtrlHandler(Some(on_exit), 1) };
    // Fond de la charte sur toute la fenêtre, curseur caché.
    out(&format!("{}{}\x1b[2J\x1b[3J\x1b[H\x1b[?25l", bg(BG), fg(TEXT)));
}

// ───────────────────────────── Titre en gros caractères ─────────────────────────────

fn glyph(c: char) -> [&'static str; 5] {
    match c {
        'A' => [" ### ", "#   #", "#####", "#   #", "#   #"],
        'E' => ["#####", "#    ", "#### ", "#    ", "#####"],
        'L' => ["#    ", "#    ", "#    ", "#    ", "#####"],
        'M' => ["#   #", "## ##", "# # #", "#   #", "#   #"],
        'O' => [" ### ", "#   #", "#   #", "#   #", " ### "],
        'R' => ["#### ", "#   #", "#### ", "#  # ", "#   #"],
        'S' => [" ####", "#    ", " ### ", "    #", "#### "],
        'T' => ["#####", "  #  ", "  #  ", "  #  ", "  #  "],
        'U' => ["#   #", "#   #", "#   #", "#   #", " ### "],
        'V' => ["#   #", "#   #", "#   #", " # # ", "  #  "],
        _ => ["     "; 5],
    }
}

/// Grille de pixels (true = plein) d'un texte en police 5 × 5, 1 colonne d'écart.
fn banner(text: &str) -> Vec<Vec<bool>> {
    let mut rows = vec![Vec::new(); 5];
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            rows.iter_mut().for_each(|r| r.push(false));
        }
        let g = glyph(ch);
        for (r, line) in g.iter().enumerate() {
            rows[r].extend(line.chars().map(|c| c == '#'));
        }
    }
    rows
}

// ───────────────────────────── Animation d'ouverture ─────────────────────────────

fn smooth(a: f32, b: f32, t: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Bruit déterministe 0–1 par pixel : ordre d'apparition du fondu.
fn hash(x: usize, y: usize, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ salt.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

/// Largeur de la bande lumineuse au front du fondu (en unités de progression).
const EDGE: f32 = 0.14;

/// Pixel révélé ? Renvoie l'intensité de l'éclat (1 = vient d'apparaître, 0 = posé).
fn dissolve(progress: f32, h: f32) -> Option<f32> {
    let p = progress * (1.0 + EDGE);
    if p < h {
        None
    } else {
        Some((1.0 - (p - h) / EDGE).clamp(0.0, 1.0))
    }
}

struct Frame {
    eye: EyeParams,
    eye_in: f32,
    title_in: f32,
    glow: f32,
    sub: f32,
}

fn frame_at(t: f32) -> Frame {
    // Petit clignement à la fin.
    let b = ((t - 2.05) / 0.22).clamp(0.0, 1.0);
    let blink = (b * std::f32::consts::PI).sin();
    Frame {
        eye: EyeParams { open: 1.0 - 0.97 * blink, ..EyeParams::FINAL },
        eye_in: smooth(0.05, 1.35, t),
        title_in: smooth(0.55, 1.75, t),
        glow: 0.16 * smooth(0.8, 1.9, t),
        sub: smooth(1.6, 2.2, t),
    }
}

struct Layout {
    w: usize,
    /// Windows Terminal : l'œil est une vraie image (Sixel) en pleine résolution.
    sixel: bool,
    eye_cols: usize,
    eye_rows: usize, // lignes de texte (2 pixels chacune)
    titles: Vec<Vec<Vec<bool>>>,
}

const SPAN_X: f32 = 1.12;
const SPAN_Y: f32 = 0.68;

fn layout() -> Layout {
    let (w, h) = console_size();
    let titles = if w >= 104 {
        vec![banner("RESOLUME AUTOSAVE")]
    } else {
        vec![banner("RESOLUME"), banner("AUTOSAVE")]
    };
    let title_rows = titles.len() * 6;
    // Hauteur de l'œil adaptée à la fenêtre (le tout doit tenir sans défiler).
    // 1 + œil + 1 + titres + sous-titre + filet, puis 2 + 4 lignes d'infos + 1 + 3 premiers logs.
    let eye_rows = h.saturating_sub(title_rows + 4 + 7 + 3).clamp(6, 30);
    let mut eye_cols = (eye_rows as f32 * 2.0 * SPAN_X / SPAN_Y).round() as usize;
    eye_cols = eye_cols.min(w.saturating_sub(2));
    let sixel = std::env::var_os("RESOLUME_AUTOSAVE_NO_SIXEL").is_none() && terminal_has_sixel();
    Layout { w, sixel, eye_cols, eye_rows, titles }
}

/// Couleur de l'œil au point (x, y) ; `grain` = ordre d'apparition du fondu.
fn eye_color(x: f32, y: f32, f: &Frame, grain: f32) -> [f32; 3] {
    // Fond : halo turquoise discret.
    let d = icon::almond(x, y, 1.0).max(0.0);
    let back = icon::mix(to_f(BG), icon::ACCENT, f.glow * (-d * 6.0).exp());
    let Some(c) = icon::eye(x, y, &f.eye) else { return back };
    match dissolve(f.eye_in, grain) {
        None => back,
        Some(flash) => icon::mix(c, [0.75, 1.0, 0.97], flash),
    }
}

/// Image de l'œil (w × h pixels), lissée 2 × 2, grains du fondu de `grain` pixels.
fn eye_image(w: usize, h: usize, grain: usize, f: &Frame) -> Vec<Rgb> {
    let mut img = Vec::with_capacity(w * h);
    for py in 0..h {
        for px in 0..w {
            let g = hash(px / grain, py / grain, 1);
            let mut acc = [0.0f32; 3];
            for s in 0..4 {
                let sx = (s % 2) as f32 * 0.5 + 0.25;
                let sy = (s / 2) as f32 * 0.5 + 0.25;
                let x = ((px as f32 + sx) / w as f32 * 2.0 - 1.0) * SPAN_X;
                let y = ((py as f32 + sy) / h as f32 * 2.0 - 1.0) * SPAN_Y;
                let c = eye_color(x, y, f, g);
                for i in 0..3 {
                    acc[i] += c[i] * 0.25;
                }
            }
            img.push(to_rgb(acc));
        }
    }
    img
}

/// Encode une image en Sixel (palette ≤ 256 couleurs, compression des répétitions).
fn sixel(img: &[Rgb], w: usize, h: usize) -> String {
    use std::collections::HashMap;
    use std::fmt::Write as _;
    // Palette : 5 bits par canal, 4 si trop de couleurs.
    let mut shift = 3;
    let (mut pal, mut idx): (Vec<Rgb>, Vec<u8>);
    loop {
        let mut map: HashMap<Rgb, u8> = HashMap::new();
        pal = Vec::new();
        idx = Vec::with_capacity(img.len());
        let mut ok = true;
        for c in img {
            let k = c.map(|v| v >> shift);
            let i = match map.get(&k) {
                Some(&i) => i,
                None => {
                    if pal.len() == 256 {
                        ok = false;
                        break;
                    }
                    map.insert(k, pal.len() as u8);
                    pal.push(*c);
                    (pal.len() - 1) as u8
                }
            };
            idx.push(i);
        }
        if ok || shift >= 6 {
            break;
        }
        shift += 1;
    }
    let mut s = String::with_capacity(w * h / 2);
    let _ = write!(s, "\x1bP0;1;0q\"1;1;{w};{h}");
    for (i, c) in pal.iter().enumerate() {
        let pc = c.map(|v| (v as u32 * 100 + 127) / 255);
        let _ = write!(s, "#{i};2;{};{};{}", pc[0], pc[1], pc[2]);
    }
    let mut bits = vec![0u8; pal.len() * w];
    let mut used = vec![false; pal.len()];
    for band in (0..h).step_by(6) {
        bits.iter_mut().for_each(|b| *b = 0);
        used.iter_mut().for_each(|u| *u = false);
        for r in 0..6.min(h - band) {
            let row = &idx[(band + r) * w..(band + r + 1) * w];
            for (x, &i) in row.iter().enumerate() {
                bits[i as usize * w + x] |= 1 << r;
                used[i as usize] = true;
            }
        }
        for (i, _) in used.iter().enumerate().filter(|(_, u)| **u) {
            let _ = write!(s, "#{i}");
            let line = &bits[i * w..(i + 1) * w];
            let mut x = 0;
            while x < w {
                let v = line[x];
                let mut n = 1;
                while x + n < w && line[x + n] == v {
                    n += 1;
                }
                let ch = (63 + v) as char;
                if n > 3 {
                    let _ = write!(s, "!{n}{ch}");
                } else {
                    (0..n).for_each(|_| s.push(ch));
                }
                x += n;
            }
            s.push('$');
        }
        s.push('-');
    }
    s.push_str("\x1b\\");
    s
}

fn title_color(row: usize) -> [f32; 3] {
    icon::mix(icon::ACCENT, [1.0, 1.0, 1.0], 0.38 * (1.0 - row as f32 / 4.0))
}

fn render(l: &Layout, f: &Frame) -> String {
    let mut s = String::with_capacity(64 * 1024);
    s.push_str("\x1b[H");
    s.push_str(&bg(BG));
    let line_end = |s: &mut String| {
        s.push_str(&bg(BG));
        s.push_str("\x1b[K\n");
    };
    line_end(&mut s);

    let pad = " ".repeat(l.w.saturating_sub(l.eye_cols) / 2);
    if l.sixel {
        // Image Sixel : Windows Terminal compte 10 × 20 pixels par case.
        let (w, h) = (l.eye_cols * 10, l.eye_rows * 20);
        let img = eye_image(w, h, 4, f);
        s.push_str(&format!("\x1b[2;{}H", l.w.saturating_sub(l.eye_cols) / 2 + 1));
        s.push_str(&sixel(&img, w, h));
        s.push_str(&format!("\x1b[{};1H", l.eye_rows + 2));
    } else {
        // Chaque caractère « ▀ » = pixel du haut (texte) + pixel du bas (fond).
        let img = eye_image(l.eye_cols, l.eye_rows * 2, 1, f);
        for r in 0..l.eye_rows {
            s.push_str(&pad);
            let mut last: Option<(Rgb, Rgb)> = None;
            for c in 0..l.eye_cols {
                let top = img[r * 2 * l.eye_cols + c];
                let bot = img[(r * 2 + 1) * l.eye_cols + c];
                if last != Some((top, bot)) {
                    s.push_str(&fg(top));
                    s.push_str(&bg(bot));
                    last = Some((top, bot));
                }
                s.push('▀');
            }
            line_end(&mut s);
        }
    }
    line_end(&mut s);

    // Titre (fondu pixel par pixel).
    for (ti, title) in l.titles.iter().enumerate() {
        let tw = title[0].len();
        let pad = " ".repeat(l.w.saturating_sub(tw) / 2);
        for (row, line) in title.iter().enumerate() {
            s.push_str(&pad);
            for (col, &on) in line.iter().enumerate() {
                let shown = if on { dissolve(f.title_in, hash(col, row + ti * 8, 2)) } else { None };
                match shown {
                    Some(flash) => {
                        s.push_str(&fg(to_rgb(icon::mix(title_color(row), [0.85, 1.0, 0.98], flash))));
                        s.push('█');
                    }
                    None => s.push(' '),
                }
            }
            line_end(&mut s);
        }
        line_end(&mut s);
    }

    // Sous-titre et filet.
    let sub = "S A U V E G A R D E   A U T O M A T I Q U E   D E S   C O M P O S I T I O N S";
    let sub = if sub.chars().count() + 2 > l.w { "Sauvegarde automatique des compositions" } else { sub };
    let n = sub.chars().count();
    let c = to_rgb(icon::mix(to_f(BG), to_f(DIM), f.sub));
    s.push_str(&" ".repeat(l.w.saturating_sub(n) / 2));
    s.push_str(&fg(c));
    s.push_str(sub);
    line_end(&mut s);
    let rule_w = (n + 8).min(l.w);
    let c = to_rgb(icon::mix(to_f(BG), to_f(ACCENT_DIM), f.sub));
    s.push_str(&" ".repeat(l.w.saturating_sub(rule_w) / 2));
    s.push_str(&fg(c));
    s.push_str(&"─".repeat(rule_w));
    s.push_str(&bg(BG));
    s.push_str("\x1b[K");
    s
}

/// Animation d'ouverture en fondu (≈ 2,4 s), puis les infos de démarrage.
pub fn intro(info: &[(&str, String)]) {
    if !fancy() {
        println!("Resolume AutoSave");
        for (k, v) in info {
            println!("{k} : {v}");
        }
        return;
    }
    let l = layout();
    const DURATION: f32 = 2.4;
    let t0 = Instant::now();
    loop {
        let t = t0.elapsed().as_secs_f32().min(DURATION);
        out(&render(&l, &frame_at(t)));
        if t >= DURATION {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut s = String::from("\n\n");
    for (k, v) in info {
        s.push_str(&format!("  {}{:<11}{}{}\n", fg(DIM), k, fg(TEXT), v));
    }
    s.push('\n');
    out(&s);
}

// ───────────────────────────── Logs ─────────────────────────────

#[derive(Clone, Copy)]
pub enum K {
    Info,
    Ok,
    Save,
    Warn,
    Err,
    Dim,
}

pub fn now() -> String {
    let mut st = SystemTimeW::default();
    unsafe { GetLocalTime(&mut st) };
    format!("{:02}:{:02}:{:02}", st.h, st.mi, st.s)
}

pub fn log(k: K, msg: &str) {
    if !fancy() {
        println!("[{}] {msg}", now());
        return;
    }
    let (chip, chip_bg, chip_fg, text) = match k {
        K::Info => (" INFO ", PANEL, DIM, TEXT),
        K::Ok => ("  OK  ", ACCENT_DIM, BRIGHT, BRIGHT),
        K::Save => (" SAVE ", ACCENT, BG, ACCENT),
        K::Warn => (" WARN ", AMBER, BG, AMBER),
        K::Err => (" ERR  ", RED, BG, RED),
        K::Dim => ("      ", BG, BG, DIM),
    };
    out(&format!(
        "  {}{}  {}{}{}{}  {}{}\n",
        fg(FAINT),
        now(),
        bg(chip_bg),
        fg(chip_fg),
        chip,
        bg(BG),
        fg(text),
        msg
    ));
}

/// Nombre avec espaces entre les milliers : 58634 → « 58 634 ».
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}
