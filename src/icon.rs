//! Icône de l'appli, dessinée par le code (même famille que Resolume Palette
//! Generator) : un œil en amande sur un carré arrondi sombre, iris turquoise
//! Resolume, et une disquette sobre dans la pupille.
//! Sert au .ico de l'exe (build.rs) et à l'animation de la console (ui.rs).

#![allow(dead_code)]

/// Accent turquoise de la charte (identique à Resolume Palette Generator).
pub const ACCENT: [f32; 3] = [64.0 / 255.0, 210.0 / 255.0, 195.0 / 255.0];

pub fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

pub fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// État de l'œil (sert à l'animation ; `EyeParams::FINAL` = l'icône).
#[derive(Clone, Copy)]
pub struct EyeParams {
    /// Ouverture des paupières, 0 = fermé, 1 = ouvert.
    pub open: f32,
    /// Rotation des teintes de l'iris arc-en-ciel (degrés).
    pub hue: f32,
    /// 0 = iris turquoise, 1 = iris arc-en-ciel.
    pub rainbow: f32,
    /// Visibilité de la disquette, 0 à 1.
    pub disk: f32,
}

impl EyeParams {
    pub const FINAL: EyeParams = EyeParams { open: 1.0, hue: 0.0, rainbow: 0.0, disk: 1.0 };
}

/// Disquette « save » sobre (u, v dans [-1, 1], y vers le bas) : true = trait clair.
fn floppy(u: f32, v: f32) -> bool {
    if u.abs() > 1.0 || v.abs() > 1.0 {
        return false;
    }
    if u - v > 1.55 {
        return false; // coin coupé en haut à droite
    }
    if (-0.62..=0.38).contains(&u) && (-0.80..=-0.28).contains(&v) {
        return false; // volet métallique
    }
    let (cx, cy) = (u, v - 0.40);
    if (cx * cx + cy * cy).sqrt() < 0.30 {
        return false; // moyeu
    }
    true
}

/// Distance signée à l'amande de l'œil (< 0 dedans).
pub fn almond(x: f32, y: f32, open: f32) -> f32 {
    let (c, rr) = (0.4224f32, 0.9224f32);
    let y = y / open.max(0.001);
    let d1 = (x * x + (y - c) * (y - c)).sqrt();
    let d2 = (x * x + (y + c) * (y + c)).sqrt();
    d1.max(d2) - rr
}

/// Couleur de l'œil au point (x, y) dans [-1, 1]², ou None hors de l'œil et de son contour.
pub fn eye(x: f32, y: f32, p: &EyeParams) -> Option<[f32; 3]> {
    let e = almond(x, y, p.open);
    if e >= 0.07 {
        return None;
    }
    if e >= 0.0 {
        return Some([0.04, 0.04, 0.04]); // contour
    }
    let mut col = [0.95, 0.95, 0.95]; // blanc de l'œil
    let d = (x * x + y * y).sqrt();
    if d < 0.50 {
        col = [0.05, 0.05, 0.05]; // bord de l'iris
    }
    if d < 0.46 {
        let a = (-y).atan2(x).to_degrees();
        let k = 0.70 + 0.30 * (d / 0.46);
        // Fibres de l'iris : légère variation selon l'angle.
        let ar = a.to_radians();
        let fib = 0.93 + 0.04 * (ar * 29.0).sin() + 0.03 * (ar * 13.0 + 1.3).sin();
        let teal = {
            let t = hsv(173.0 + 10.0 * (d / 0.46 - 0.5), 0.72, k * fib);
            mix(t, ACCENT, 0.25)
        };
        let rainbow = hsv(a + p.hue, 0.85, k * fib);
        col = mix(teal, rainbow, p.rainbow);
    }
    if d < 0.30 {
        col = [0.02, 0.02, 0.02]; // pupille
        let h = 0.165;
        if p.disk > 0.0 && floppy(x / h, y / h) {
            col = mix(col, [0.86, 0.94, 0.93], p.disk);
        }
    }
    let (hx, hy) = (x + 0.24, y + 0.19);
    if (hx * hx + hy * hy).sqrt() < 0.055 {
        col = [1.0, 1.0, 1.0]; // reflet
    }
    Some(col)
}

/// Couleur (RVB 0–1, alpha 0–1) de l'icône au point (x, y) dans [-1, 1]².
fn shade(x: f32, y: f32) -> ([f32; 3], f32) {
    // Fond : carré arrondi.
    let (hw, r) = (0.94f32, 0.36f32);
    let qx = (x.abs() - (hw - r)).max(0.0);
    let qy = (y.abs() - (hw - r)).max(0.0);
    if (qx * qx + qy * qy).sqrt() > r {
        return ([0.0; 3], 0.0);
    }
    let col = eye(x, y, &EyeParams::FINAL).unwrap_or([0.13, 0.13, 0.13]);
    (col, 1.0)
}

/// Image RVBA (non prémultipliée) de `size`×`size`, suréchantillonnée 4×4.
pub fn render(size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 3];
            let mut a = 0.0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = ((px * SS + sx) as f32 + 0.5) / (size * SS) as f32 * 2.0 - 1.0;
                    let y = ((py * SS + sy) as f32 + 0.5) / (size * SS) as f32 * 2.0 - 1.0;
                    let (c, al) = shade(x, y);
                    for i in 0..3 {
                        acc[i] += c[i] * al;
                    }
                    a += al;
                }
            }
            let n = (SS * SS) as f32;
            for v in acc {
                let c = if a > 0.0 { v / a } else { 0.0 };
                out.push((c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
            out.push((a / n * 255.0 + 0.5) as u8);
        }
    }
    out
}

/// Fichier .ico (images BMP 32 bits) avec les tailles données.
pub fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| {
            let rgba = render(s);
            let mut b = Vec::new();
            let mask_row = s.div_ceil(32) * 4;
            let img_len = s * s * 4 + mask_row * s;
            for v in [40u32, s, s * 2] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&32u16.to_le_bytes());
            for v in [0u32, img_len, 0, 0, 0, 0] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            for y in (0..s).rev() {
                for x in 0..s {
                    let i = ((y * s + x) * 4) as usize;
                    b.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
                }
            }
            b.extend(std::iter::repeat_n(0u8, (mask_row * s) as usize));
            b
        })
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&s, img) in sizes.iter().zip(&images) {
        let d = if s >= 256 { 0 } else { s as u8 };
        out.extend_from_slice(&[d, d, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(img.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend(img);
    }
    out
}
