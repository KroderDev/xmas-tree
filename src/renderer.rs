use crate::color::{Rgb, Theme};
use crate::snow::SnowField;
use crate::tree::{GlowKind, PointKind, TreeModel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    /// 1×2 square TrueColor subpixels (`▀`/`▄`/`█`) preserving transparent terminal background.
    HalfBlock,
    /// 2×4 ultra-sharp Braille subpixels (`⠀`..`⣿`) with TrueColor foreground & transparent bg.
    Braille,
}

impl RenderMode {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "halfblock" | "half" | "blocks" | "block" | "hd" => Some(Self::HalfBlock),
            "braille" | "dots" | "uhd" | "ultra" => Some(Self::Braille),
            _ => None,
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::HalfBlock => Self::Braille,
            Self::Braille => Self::HalfBlock,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HalfBlock => "HalfBlock 24-bit",
            Self::Braille => "Braille UHD",
        }
    }
}

/// Pixel occupancy tag for depth-aware glow and transparent background handling.
const OCC_EMPTY: u8 = 0;
const OCC_SURFACE: u8 = 1;
const OCC_EMISSIVE: u8 = 2;
const OCC_GLOW: u8 = 3;

/// Fast reusable 3D Z-buffer & TrueColor ANSI encoder.
pub struct Renderer {
    cols: usize,
    rows: usize,
    mode: RenderMode,
    sub_w: usize,
    sub_h: usize,
    zbuf: Vec<f32>,
    colors: Vec<Rgb>,
    occ: Vec<u8>,
}

impl Renderer {
    pub fn new(cols: usize, rows: usize, mode: RenderMode) -> Self {
        let mut r = Self {
            cols: 0,
            rows: 0,
            mode,
            sub_w: 0,
            sub_h: 0,
            zbuf: Vec::new(),
            colors: Vec::new(),
            occ: Vec::new(),
        };
        r.resize(cols, rows, mode);
        r
    }

    pub fn resize(&mut self, cols: usize, rows: usize, mode: RenderMode) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if self.cols == cols && self.rows == rows && self.mode == mode {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.mode = mode;
        let (sx, sy) = match mode {
            RenderMode::HalfBlock => (1, 2),
            RenderMode::Braille => (2, 4),
        };
        self.sub_w = cols * sx;
        self.sub_h = rows * sy;
        let len = self.sub_w * self.sub_h;
        self.zbuf.resize(len, 0.0);
        self.colors.resize(len, Rgb::BLACK);
        self.occ.resize(len, OCC_EMPTY);
    }

    #[cfg(test)]
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Renders one complete frame of the rotating 3D tree, luminous ornaments, golden star,
    /// and animated depth-tested snow into the internal Z-buffer.
    pub fn render_scene(
        &mut self,
        tree: &TreeModel,
        snow: Option<&SnowField>,
        theme: &Theme,
        angle: f32,
        time: f32,
    ) {
        self.zbuf.fill(0.0);
        self.occ.fill(OCC_EMPTY);

        let sw = self.sub_w as f32;
        let sh = self.sub_h as f32;
        if sw < 2.0 || sh < 2.0 {
            return;
        }

        // Camera setup: slightly elevated gentle downward pitch so conical boughs and snowy base shine
        let cam_dist = 3.25f32;
        let y_mid = 0.06f32;
        let tilt = 0.135f32;
        let (sin_t, cos_t) = tilt.sin_cos();
        let (sin_a, cos_a) = angle.sin_cos();

        // Scale to fit both height (base -1.01 to star tip +1.21) and width (+/- 0.88) cleanly
        let focal_h = (sh * 0.455) * cam_dist / 1.24;
        let focal_w = (sw * 0.455) * cam_dist / 0.94;
        let focal = focal_h.min(focal_w);

        let cx = sw * 0.5;
        let cy = sh * 0.51;

        // Lighting vectors in camera space (camera sits at -Z looking toward +Z)
        // Key light: front-top-right; fill light: subtle front-left sky fill
        const LX: f32 = 0.44;
        const LY: f32 = 0.64;
        const LZ: f32 = -0.63;
        // Halfway vector H = normalize(L + V) where V = (0, 0, -1)
        const HX: f32 = 0.242;
        const HY: f32 = 0.352;
        const HZ: f32 = -0.904;

        let sub_w_i = self.sub_w as isize;
        let sub_h_i = self.sub_h as isize;
        let sub_w = self.sub_w;

        // 1. Project & rasterize all 15,500+ tree points into the Z-buffer
        for p in &tree.points {
            // Rotate around Y axis
            let rx = p.x * cos_a - p.z * sin_a;
            let rz = p.x * sin_a + p.z * cos_a;

            // Tilt around X axis (camera pitch)
            let y0 = p.y - y_mid;
            let ty = y0 * cos_t - rz * sin_t;
            let tz = y0 * sin_t + rz * cos_t;

            let depth = tz + cam_dist;
            if depth <= 0.35 {
                continue;
            }
            let inv_z = 1.0 / depth;

            let sx = (cx + rx * inv_z * focal) as isize;
            let sy = (cy - ty * inv_z * focal) as isize;
            if sx < 0 || sx >= sub_w_i || sy < 0 || sy >= sub_h_i {
                continue;
            }

            // Tiny depth bias for luminous ornaments/garland/star so they never z-fight with adjacent needles
            let z_test = match p.kind {
                PointKind::Ornament | PointKind::Garland | PointKind::Star => inv_z + 0.0045,
                _ => inv_z,
            };

            let idx = (sy as usize) * sub_w + (sx as usize);
            if z_test <= self.zbuf[idx] {
                continue;
            }

            // Rotate normal into camera space for smooth 3D directional & specular shading
            let rnx = p.nx * cos_a - p.nz * sin_a;
            let rnz = p.nx * sin_a + p.nz * cos_a;
            let tny = p.ny * cos_t - rnz * sin_t;
            let tnz = p.ny * sin_t + rnz * cos_t;

            let diff = (rnx * LX + tny * LY + tnz * LZ).max(0.0);
            // Smooth depth cueing: front of the tree pops forward, rear recedes subtly into shadow
            let depth_cue = (1.0 - tz * 0.26).clamp(0.60, 1.18);

            let (rgb, occ_tag) = match p.kind {
                PointKind::Foliage => {
                    // Two-segment foliage color gradient based on radial shell & tip prominence
                    let base = if p.shade_param < 0.55 {
                        theme
                            .foliage_inner
                            .lerp(theme.foliage_mid, p.shade_param / 0.55)
                    } else {
                        theme
                            .foliage_mid
                            .lerp(theme.foliage_tip, (p.shade_param - 0.55) / 0.45)
                    };

                    // Subtle rim frost / highlight on grazing edges near top tips
                    let rim = (1.0 - (-tnz).max(0.0)).powf(2.6) * p.shade_param * 0.38;
                    let tinted = base.lerp(theme.foliage_rim, rim);

                    // Natural needle tone jitter + volumetric AO + directional light
                    let jitter = 0.90 + (p.palette_idx as f32) * (0.20 / 255.0);
                    let ao = 0.34 + 0.66 * p.shade_param;
                    let light = (0.36 + 0.78 * diff) * ao * depth_cue * jitter;
                    (tinted.scale(light), OCC_SURFACE)
                }

                PointKind::Trunk => {
                    let bark = theme.trunk_dark.lerp(theme.trunk_light, p.shade_param);
                    let light = (0.35 + 0.78 * diff) * depth_cue;
                    (bark.scale(light), OCC_SURFACE)
                }

                PointKind::BaseSnow => {
                    let snow_c = theme
                        .base_snow_shadow
                        .lerp(theme.base_snow_bright, p.shade_param);
                    let twinkle = 0.94 + 0.08 * (time * 1.8 + p.phase).sin();
                    let light = (0.48 + 0.56 * diff) * depth_cue * twinkle;
                    (snow_c.scale(light), OCC_SURFACE)
                }

                PointKind::Garland => {
                    let base = theme.garland_lights[(p.palette_idx as usize) % 3];
                    // Travelling luminous wave spiraling continuously around the tree
                    let wave = 0.5 + 0.5 * (time * 3.8 - p.phase).sin();
                    let sparkle = 0.5 + 0.5 * (time * 7.5 + p.phase * 2.3).cos();
                    let pulse = 0.58 + 0.42 * wave + 0.25 * sparkle * p.shade_param;
                    let col = base.scale(pulse * depth_cue);
                    let bright = if wave > 0.78 {
                        col.lerp(Rgb::WHITE, (wave - 0.78) * 1.4)
                    } else {
                        col
                    };
                    (bright, OCC_EMISSIVE)
                }

                PointKind::Ornament => {
                    let base = theme.ornaments[(p.palette_idx as usize) % 4];
                    let spec = (rnx * HX + tny * HY + tnz * HZ).max(0.0).powi(10);
                    // Gentle rhythmic luminous breathing per bauble
                    let glow_pulse = 0.76 + 0.36 * (0.5 + 0.5 * (time * 2.4 + p.phase).sin());
                    let body = base.scale((0.55 + 0.62 * diff) * glow_pulse * depth_cue);
                    let glossy = body.add_glow(Rgb::WHITE, spec * 0.85);
                    (glossy, OCC_EMISSIVE)
                }

                PointKind::Star => {
                    // Self-luminous metallic golden star: warm gold floor so shadow facets
                    // glow rich amber-gold instead of dull gray, with bright specular core glint!
                    let spec = (rnx * HX + tny * HY + tnz * HZ).max(0.0).powi(5);
                    let shimmer = 0.92 + 0.16 * (time * 3.2 + p.phase).sin();
                    let warm_shadow = theme.star_halo.lerp(theme.star_gold, 0.52 + 0.48 * diff);
                    let facet = warm_shadow
                        .lerp(theme.star_core, (p.shade_param * 0.45 + spec * 0.72).min(1.0));
                    let radiant = facet.scale(shimmer).add_glow(theme.star_core, spec * 0.42);
                    (radiant, OCC_EMISSIVE)
                }
            };

            self.zbuf[idx] = z_test;
            self.colors[idx] = rgb;
            self.occ[idx] = occ_tag;
        }

        // 2. Depth-tested additive bloom/glow for ornaments, fairy lights, and the golden star
        self.apply_glow_pass(
            tree, theme, cam_dist, y_mid, sin_a, cos_a, sin_t, cos_t, focal, cx, cy, time,
        );

        // 3. Depth-tested 3D animated snowfall (drifts both behind & in front of the tree!)
        if let Some(snow_field) = snow {
            for flake in &snow_field.flakes {
                let y0 = flake.y - y_mid;
                let ty = y0 * cos_t - flake.z * sin_t;
                let tz = y0 * sin_t + flake.z * cos_t;
                let depth = tz + cam_dist;
                if depth <= 0.45 {
                    continue;
                }
                let inv_z = 1.0 / depth;
                let sx = (cx + flake.x * inv_z * focal) as isize;
                let sy = (cy - ty * inv_z * focal) as isize;
                if sx < 0 || sx >= sub_w_i || sy < 0 || sy >= sub_h_i {
                    continue;
                }

                let twinkle = 0.80 + 0.20 * (time * 3.0 + flake.phase).sin();
                let depth_t = ((1.25 - flake.z) / 2.50).clamp(0.0, 1.0);
                let flake_rgb = theme
                    .snow_far
                    .lerp(theme.snow_near, depth_t)
                    .scale(flake.brightness * twinkle);

                let idx = (sy as usize) * sub_w + (sx as usize);
                if inv_z > self.zbuf[idx] {
                    self.zbuf[idx] = inv_z;
                    self.colors[idx] = flake_rgb;
                    self.occ[idx] = OCC_SURFACE;
                }

                // Larger foreground snowflakes add a crisp extra subpixel in Braille/large HalfBlock views
                if flake.size > 1 && self.sub_w >= 64 {
                    let nx = sx + 1;
                    if nx < sub_w_i {
                        let nidx = (sy as usize) * sub_w + (nx as usize);
                        if inv_z > self.zbuf[nidx] {
                            self.zbuf[nidx] = inv_z;
                            self.colors[nidx] = flake_rgb.scale(0.82);
                            self.occ[nidx] = OCC_SURFACE;
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_glow_pass(
        &mut self,
        tree: &TreeModel,
        theme: &Theme,
        cam_dist: f32,
        y_mid: f32,
        sin_a: f32,
        cos_a: f32,
        sin_t: f32,
        cos_t: f32,
        focal: f32,
        cx: f32,
        cy: f32,
        time: f32,
    ) {
        let sub_w_i = self.sub_w as isize;
        let sub_h_i = self.sub_h as isize;
        let sub_w = self.sub_w;

        // Avoid glowing too aggressively on tiny terminals
        let size_scale = (focal / 65.0).clamp(0.45, 1.45);

        for g in &tree.glows {
            let rx = g.x * cos_a - g.z * sin_a;
            let rz = g.x * sin_a + g.z * cos_a;
            let y0 = g.y - y_mid;
            let ty = y0 * cos_t - rz * sin_t;
            let tz = y0 * sin_t + rz * cos_t;
            let depth = tz + cam_dist;
            if depth <= 0.4 {
                continue;
            }
            let inv_z = 1.0 / depth;
            let px = cx + rx * inv_z * focal;
            let py = cy - ty * inv_z * focal;
            let sx = px as isize;
            let sy = py as isize;
            if sx < 0 || sx >= sub_w_i || sy < 0 || sy >= sub_h_i {
                continue;
            }

            // Depth-visibility test: if the emitter is behind the opaque front of the tree, skip its bloom!
            let center_idx = (sy as usize) * sub_w + (sx as usize);
            let occluded = match g.kind {
                GlowKind::StarCore | GlowKind::StarTip => false,
                _ => self.zbuf[center_idx] > inv_z + 0.025,
            };
            if occluded {
                continue;
            }

            let (glow_rgb, pulse, is_star) = match g.kind {
                GlowKind::Ornament => (
                    theme.ornaments[(g.palette_idx as usize) % 4],
                    0.62 + 0.38 * (0.5 + 0.5 * (time * 2.4 + g.phase).sin()),
                    false,
                ),
                GlowKind::Garland => (
                    theme.garland_lights[(g.palette_idx as usize) % 3],
                    0.45 + 0.55 * (0.5 + 0.5 * (time * 3.8 - g.phase).sin()),
                    false,
                ),
                GlowKind::StarCore => (
                    theme.star_halo,
                    0.82 + 0.18 * (time * 2.8).sin(),
                    true,
                ),
                GlowKind::StarTip => (
                    theme.star_gold,
                    0.55 + 0.45 * (0.5 + 0.5 * (time * 4.2 + g.phase).sin()),
                    true,
                ),
            };

            let rad_px = (g.radius * inv_z * focal).clamp(1.2, 10.0 * size_scale);
            let rad_i = rad_px.ceil() as isize;
            let inv_rad = 1.0 / rad_px;
            let base_strength = g.intensity * pulse;

            let y_start = (sy - rad_i).max(0);
            let y_end = (sy + rad_i).min(sub_h_i - 1);
            let x_start = (sx - rad_i).max(0);
            let x_end = (sx + rad_i).min(sub_w_i - 1);

            for y in y_start..=y_end {
                let dy = y as f32 + 0.5 - py;
                let row_off = (y as usize) * sub_w;
                for x in x_start..=x_end {
                    let dx = x as f32 + 0.5 - px;
                    let dist_norm = (dx * dx + dy * dy).sqrt() * inv_rad;
                    if dist_norm >= 1.0 {
                        continue;
                    }

                    // Quadratic soft bloom falloff
                    let falloff = (1.0 - dist_norm) * (1.0 - dist_norm);
                    let strength = base_strength * falloff;
                    let idx = row_off + (x as usize);

                    match self.occ[idx] {
                        OCC_SURFACE | OCC_EMISSIVE => {
                            // Cast warm luminous light onto nearby foliage / surfaces at similar depth
                            if (self.zbuf[idx] - inv_z).abs() < 0.08 || is_star {
                                self.colors[idx] =
                                    self.colors[idx].add_glow(glow_rgb, strength * 0.58);
                            }
                        }
                        OCC_EMPTY | OCC_GLOW => {
                            // Only draw crisp air-glow rays around the golden star so dark/transparent
                            // terminals stay razor-clean without muddy halos around the tree body.
                            if is_star {
                                // Subtle 4-way starlight flare cross + warm core halo
                                let ax = dx.abs();
                                let ay = dy.abs();
                                let cross_boost = if ax < 1.25 || ay < 1.25 { 1.35 } else { 0.55 };
                                let air_strength = strength * cross_boost * 0.52;
                                if air_strength > 0.14 {
                                    let prev = if self.occ[idx] == OCC_GLOW {
                                        self.colors[idx]
                                    } else {
                                        Rgb::BLACK
                                    };
                                    let next = prev.add_glow(glow_rgb, air_strength);
                                    if next.luminance() > 30.0 {
                                        self.colors[idx] = next;
                                        self.occ[idx] = OCC_GLOW;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Encodes a single terminal row `row` (0..rows) into `out` as optimized 24-bit TrueColor ANSI.
    /// Ends with SGR reset (`\x1b[0m`) so it can be cleanly composed side-by-side with a welcome panel.
    pub fn encode_row(&self, row: usize, out: &mut Vec<u8>) {
        if row >= self.rows {
            return;
        }
        match self.mode {
            RenderMode::HalfBlock => self.encode_row_halfblock(row, out),
            RenderMode::Braille => self.encode_row_braille(row, out),
        }
    }

    fn encode_row_halfblock(&self, row: usize, out: &mut Vec<u8>) {
        let top_off = (row * 2) * self.sub_w;
        let bot_off = (row * 2 + 1) * self.sub_w;

        let mut cur_fg: Option<Rgb> = None;
        let mut cur_bg: Option<Rgb> = None;

        for x in 0..self.cols {
            let ti = top_off + x;
            let bi = bot_off + x;
            let top = if self.occ[ti] != OCC_EMPTY {
                Some(self.colors[ti])
            } else {
                None
            };
            let bot = if self.occ[bi] != OCC_EMPTY {
                Some(self.colors[bi])
            } else {
                None
            };

            match (top, bot) {
                (None, None) => {
                    if cur_bg.is_some() {
                        out.extend_from_slice(b"\x1b[49m");
                        cur_bg = None;
                    }
                    out.push(b' ');
                }
                (Some(t), None) => {
                    if cur_bg.is_some() {
                        out.extend_from_slice(b"\x1b[49m");
                        cur_bg = None;
                    }
                    if cur_fg != Some(t) {
                        write_fg(out, t);
                        cur_fg = Some(t);
                    }
                    // Upper half block '▀' (U+2580)
                    out.extend_from_slice("\u{2580}".as_bytes());
                }
                (None, Some(b)) => {
                    if cur_bg.is_some() {
                        out.extend_from_slice(b"\x1b[49m");
                        cur_bg = None;
                    }
                    if cur_fg != Some(b) {
                        write_fg(out, b);
                        cur_fg = Some(b);
                    }
                    // Lower half block '▄' (U+2584)
                    out.extend_from_slice("\u{2584}".as_bytes());
                }
                (Some(t), Some(b)) if t == b => {
                    if cur_bg == Some(t) {
                        out.push(b' ');
                    } else {
                        if cur_fg != Some(t) {
                            write_fg(out, t);
                            cur_fg = Some(t);
                        }
                        // Full block '█' (U+2588) covers background completely
                        out.extend_from_slice("\u{2588}".as_bytes());
                    }
                }
                (Some(t), Some(b)) => {
                    if cur_fg != Some(t) {
                        write_fg(out, t);
                        cur_fg = Some(t);
                    }
                    if cur_bg != Some(b) {
                        write_bg(out, b);
                        cur_bg = Some(b);
                    }
                    out.extend_from_slice("\u{2580}".as_bytes());
                }
            }
        }

        if cur_fg.is_some() || cur_bg.is_some() {
            out.extend_from_slice(b"\x1b[0m");
        }
    }

    fn encode_row_braille(&self, row: usize, out: &mut Vec<u8>) {
        // Unicode Braille bit offsets for (dx, dy) in 2×4 cell
        const DOT_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

        let base_y = row * 4;
        let sub_w = self.sub_w;
        let mut cur_fg: Option<Rgb> = None;

        for x in 0..self.cols {
            let base_x = x * 2;
            let mut mask = 0u8;
            let mut best_score = -1.0f32;
            let mut best_rgb = Rgb::BLACK;

            for dx in 0..2 {
                let sx = base_x + dx;
                for dy in 0..4 {
                    let idx = (base_y + dy) * sub_w + sx;
                    let occ = self.occ[idx];
                    if occ == OCC_EMPTY {
                        continue;
                    }
                    mask |= DOT_BITS[dx][dy];

                    // Pick frontmost Z-buffer dot, gently prioritizing emissive ornaments/star
                    // when close in depth so luminous highlights shine without drowning pine needles.
                    let bonus = if occ == OCC_EMISSIVE {
                        0.014
                    } else if occ == OCC_GLOW {
                        -0.5
                    } else {
                        0.0
                    };
                    let score = self.zbuf[idx] + bonus;
                    if score > best_score {
                        best_score = score;
                        best_rgb = self.colors[idx];
                    }
                }
            }

            if mask == 0 {
                out.push(b' ');
            } else {
                if cur_fg != Some(best_rgb) {
                    write_fg(out, best_rgb);
                    cur_fg = Some(best_rgb);
                }
                // Direct 3-byte UTF-8 encoding of U+2800 | mask
                out.push(0xE2);
                out.push(0xA0 | (mask >> 6));
                out.push(0x80 | (mask & 0x3F));
            }
        }

        if cur_fg.is_some() {
            out.extend_from_slice(b"\x1b[0m");
        }
    }
}

#[inline]
pub fn write_fg(out: &mut Vec<u8>, c: Rgb) {
    out.extend_from_slice(b"\x1b[38;2;");
    push_u8(out, c.r);
    out.push(b';');
    push_u8(out, c.g);
    out.push(b';');
    push_u8(out, c.b);
    out.push(b'm');
}

#[inline]
pub fn write_bg(out: &mut Vec<u8>, c: Rgb) {
    out.extend_from_slice(b"\x1b[48;2;");
    push_u8(out, c.r);
    out.push(b';');
    push_u8(out, c.g);
    out.push(b';');
    push_u8(out, c.b);
    out.push(b'm');
}

#[inline]
pub fn push_u8(out: &mut Vec<u8>, n: u8) {
    if n >= 100 {
        out.push(b'0' + (n / 100));
        out.push(b'0' + ((n / 10) % 10));
        out.push(b'0' + (n % 10));
    } else if n >= 10 {
        out.push(b'0' + (n / 10));
        out.push(b'0' + (n % 10));
    } else {
        out.push(b'0' + n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::THEME_CLASSIC;
    use crate::tree::{DEFAULT_POINT_COUNT, TreeModel};

    #[test]
    fn zbuffer_renders_nonempty_truecolor_rows_in_both_modes() {
        let tree = TreeModel::generate(DEFAULT_POINT_COUNT);
        let snow = SnowField::new(180);

        for mode in [RenderMode::HalfBlock, RenderMode::Braille] {
            let mut renderer = Renderer::new(42, 22, mode);
            renderer.render_scene(&tree, Some(&snow), &THEME_CLASSIC, 0.5, 1.0);

            let mut out = Vec::new();
            for row in 0..renderer.rows() {
                renderer.encode_row(row, &mut out);
                out.push(b'\n');
            }
            let text = String::from_utf8(out).expect("valid UTF-8 ANSI output");
            assert!(text.contains("\x1b[38;2;"), "Expected 24-bit TrueColor SGR");
            assert_eq!(text.lines().count(), 22);
        }
    }

    #[test]
    fn zbuffer_occludes_farther_points_behind_closer_points() {
        use crate::tree::{PointKind, TreePoint};

        // Two points along the exact same camera viewing ray (accounting for tilt = 0.135 rad):
        // ty = (y - 0.06)*cos(t) - z*sin(t) == 0  =>  y = 0.06 + z*tan(0.135)
        let tan_t = 0.135f32.tan();
        let far_point = TreePoint {
            x: 0.0,
            y: 0.06 + 0.5 * tan_t,
            z: 0.5,
            nx: 0.0,
            ny: 0.0,
            nz: -1.0,
            kind: PointKind::Foliage,
            palette_idx: 128,
            shade_param: 0.9,
            phase: 0.0,
        };
        let near_point = TreePoint {
            x: 0.0,
            y: 0.06 - 0.5 * tan_t,
            z: -0.5,
            nx: 0.0,
            ny: 0.0,
            nz: -1.0,
            kind: PointKind::Ornament,
            palette_idx: 0, // Ruby red
            shade_param: 1.0,
            phase: 0.0,
        };
        // Put near_point FIRST and far_point SECOND to ensure far_point cannot overwrite near_point
        let model = TreeModel {
            points: vec![near_point, far_point],
            glows: Vec::new(),
            garland_count: 0,
            ornament_count: 1,
            star_count: 0,
        };
        let mut renderer = Renderer::new(20, 20, RenderMode::HalfBlock);
        renderer.render_scene(&model, None, &THEME_CLASSIC, 0.0, 0.0);

        let lit_pixels: Vec<Rgb> = renderer
            .occ
            .iter()
            .zip(renderer.colors.iter())
            .filter_map(|(&o, &c)| if o != OCC_EMPTY { Some(c) } else { None })
            .collect();
        assert!(!lit_pixels.is_empty());
        // Dominant channel of surviving front pixel must be red (near ornament), not green (far foliage)
        assert!(
            lit_pixels.iter().all(|c| c.r > c.g),
            "Z-buffer failed to occlude rear green point behind front red point: {:?}",
            lit_pixels
        );
    }
}
