use std::f32::consts::{PI, TAU};

/// Default point cloud size (>= 15,500 points as required).
pub const DEFAULT_POINT_COUNT: usize = 17_500;
pub const MIN_POINT_COUNT: usize = 15_500;

/// Fast deterministic PRNG (SplitMix64) for reproducible, zero-allocation geometry generation.
#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        // Uniform in [0.0, 1.0)
        ((self.next_u64() >> 40) as f32) * (1.0 / ((1u32 << 24) as f32))
    }

    #[inline]
    pub fn range(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * self.next_f32()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointKind {
    Foliage,
    Trunk,
    BaseSnow,
    Garland,
    Ornament,
    Star,
}

/// A single 3D point in the tree's local coordinate system.
/// Packed tightly so 17,500+ points fit well inside L2 cache (~630 KB).
#[derive(Debug, Clone, Copy)]
pub struct TreePoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub nx: f32,
    pub ny: f32,
    pub nz: f32,
    pub kind: PointKind,
    /// Theme color index (ornament slot / garland light slot / variant)
    pub palette_idx: u8,
    /// Auxiliary 0..1 parameter (radial depth for foliage, edge highlight for star, etc.)
    pub shade_param: f32,
    /// Animation phase offset in [0, TAU) for twinkling lights / luminous pulse
    pub phase: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlowKind {
    Ornament,
    Garland,
    StarCore,
    StarTip,
}

/// Light emitter that casts a depth-tested screen-space additive halo/bloom.
#[derive(Debug, Clone, Copy)]
pub struct GlowEmitter {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub kind: GlowKind,
    pub palette_idx: u8,
    pub phase: f32,
    /// Radius in world units (scaled by perspective projection)
    pub radius: f32,
    pub intensity: f32,
}

pub struct TreeModel {
    pub points: Vec<TreePoint>,
    pub glows: Vec<GlowEmitter>,
    #[cfg(test)]
    pub garland_count: usize,
    #[cfg(test)]
    pub ornament_count: usize,
    #[cfg(test)]
    pub star_count: usize,
}

const CANOPY_Y_MIN: f32 = -0.68;
const CANOPY_Y_MAX: f32 = 0.89;
const CANOPY_TIERS: f32 = 7.0;
const STAR_CENTER_Y: f32 = 1.03;

/// Computes the outer surface radius and downward branch droop at normalized canopy height `t` in [0, 1]
/// and azimuth angle `theta`. Shared between foliage, garlands, and ornaments so everything hugs the boughs.
#[inline]
fn canopy_surface(t: f32, theta: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    // Natural conical spruce profile with slightly fuller lower skirt
    let env = 0.79 * (1.0 - t).powf(0.84) + 0.025 * (1.0 - t);

    // 7 distinct overlapping bough tiers that flare outward at their lower skirt
    let tier_pos = t * CANOPY_TIERS;
    let tier_idx = tier_pos.floor();
    let tier_frac = tier_pos - tier_idx; // 0 at bottom of tier, 1 at top of tier
    let tier_flare = 0.62 + 0.42 * (1.0 - tier_frac).powf(0.72);

    // Organic radial branch lobes per tier, rotated by golden angle between tiers
    let arms = (11.0 - 4.0 * t).round().max(5.0);
    let tier_rot = tier_idx * 2.399_963_2;
    let lobe = 0.84 + 0.16 * (arms * theta + tier_rot).cos();
    let fine_tuft = 0.94 + 0.06 * (arms * 2.0 * theta - tier_rot * 1.7).sin();

    let radius = env * tier_flare * lobe * fine_tuft;
    // Outer branch tips droop gently downward under snow/ornament weight
    let droop = 0.068 * (1.0 - tier_frac) * (1.0 - 0.52 * t);
    (radius, droop)
}

#[inline]
fn normalize3(x: f32, y: f32, z: f32) -> (f32, f32, f32) {
    let len = (x * x + y * y + z * z).sqrt();
    if len > 1e-6 {
        (x / len, y / len, z / len)
    } else {
        (0.0, 1.0, 0.0)
    }
}

impl TreeModel {
    pub fn generate(target_points: usize) -> Self {
        let total = target_points.max(1000);
        let mut rng = Rng::new(0xC4C4_2026_1225_7777);

        // Allocate point budget across structural components so the default 17,500
        // (or any >= 15,500 target) has lush foliage, plush snow mound, jewel ornaments,
        // spaced twinkling fairy lights, and a dual-plane 3D golden star.
        let trunk_count = ((total as f32) * 0.052).round() as usize;
        let base_snow_count = ((total as f32) * 0.068).round() as usize;
        let garland_bulbs = 92usize;
        let pts_per_bulb = 7usize;
        let garland_count = garland_bulbs * pts_per_bulb;
        let ornament_spheres = 42usize;
        let pts_per_ornament = ((total as f32 * 0.078) / ornament_spheres as f32)
            .round()
            .max(24.0) as usize;
        let ornament_count = ornament_spheres * pts_per_ornament;
        let star_count = ((total as f32) * 0.058).round().max(760.0) as usize;
        let non_foliage = trunk_count + base_snow_count + garland_count + ornament_count + star_count;
        let foliage_count = total.saturating_sub(non_foliage).max(total / 2);

        let mut points = Vec::with_capacity(foliage_count + non_foliage);
        let mut glows = Vec::with_capacity(ornament_spheres + garland_bulbs + 16);

        // 1. Multi-tiered volumetric spruce foliage
        generate_foliage(&mut rng, foliage_count, &mut points);

        // 2. Sculpted bark trunk
        generate_trunk(&mut rng, trunk_count, &mut points);

        // 3. Plush snowy drift pedestal at tree base
        generate_base_snow(&mut rng, base_snow_count, &mut points);

        // 4. Spaced helical fairy-light micro-bulbs
        generate_garlands(&mut rng, garland_bulbs, pts_per_bulb, &mut points, &mut glows);

        // 5. 3D spherical luminous ornaments nestled on boughs
        generate_ornaments(
            &mut rng,
            ornament_spheres,
            pts_per_ornament,
            &mut points,
            &mut glows,
        );

        // 6. Dual-plane 3D faceted 5-pointed golden star at apex
        generate_golden_star(&mut rng, star_count, &mut points, &mut glows);

        Self {
            points,
            glows,
            #[cfg(test)]
            garland_count,
            #[cfg(test)]
            ornament_count,
            #[cfg(test)]
            star_count,
        }
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }
}

fn generate_foliage(rng: &mut Rng, count: usize, points: &mut Vec<TreePoint>) {
    for _ in 0..count {
        // Sample height weighted by surface area ~ (1 - t) so the wider bottom stays just as dense as the spire
        let u = rng.next_f32();
        let t = 1.0 - (1.0 - u).powf(0.57);
        let theta = rng.range(0.0, TAU);
        let (max_r, max_droop) = canopy_surface(t, theta);

        // Concentrate ~75% near the lush outer needle shell and ~25% in the deep inner canopy
        let radial = if rng.next_f32() < 0.75 {
            0.66 + 0.34 * rng.next_f32().powf(0.55)
        } else {
            0.18 + 0.48 * rng.next_f32().sqrt()
        };

        let r = max_r * radial;
        let droop = max_droop * radial.powf(1.4);
        let y_jitter = rng.range(-0.022, 0.022) * (1.0 - 0.5 * t);
        let y = CANOPY_Y_MIN + t * (CANOPY_Y_MAX - CANOPY_Y_MIN) - droop + y_jitter;

        let (sin_th, cos_th) = theta.sin_cos();
        let x = r * cos_th;
        let z = r * sin_th;

        // Outward spruce normal tilted slightly upward for natural top-down lighting + subtle needle scatter
        let slope_y = 0.42 + 0.25 * (1.0 - radial);
        let (nx, ny, nz) = normalize3(
            cos_th + rng.range(-0.18, 0.18),
            slope_y + rng.range(-0.16, 0.16),
            sin_th + rng.range(-0.18, 0.18),
        );

        // Shade parameter encodes radial prominence + slight vertical frost/sun tip bias
        let shade_param = (radial * 0.78 + t * 0.16 + rng.range(-0.08, 0.08)).clamp(0.0, 1.0);
        let variant = (rng.next_u64() & 0xFF) as u8;

        points.push(TreePoint {
            x,
            y,
            z,
            nx,
            ny,
            nz,
            kind: PointKind::Foliage,
            palette_idx: variant,
            shade_param,
            phase: rng.range(0.0, TAU),
        });
    }
}

fn generate_trunk(rng: &mut Rng, count: usize, points: &mut Vec<TreePoint>) {
    let y_bot = -0.95;
    let y_top = -0.58;

    for _ in 0..count {
        let v = rng.next_f32();
        let y = y_bot + v * (y_top - y_bot);
        let theta = rng.range(0.0, TAU);

        // Slight root flare near bottom and subtle bark grooves
        let root_flare = 0.042 * (1.0 - v).powf(2.4);
        let bark_ridge = 1.0 + 0.055 * (theta * 9.0 + y * 5.0).sin();
        let base_r = (0.118 - 0.028 * v + root_flare) * bark_ridge;
        let radial = 0.78 + 0.22 * rng.next_f32().sqrt();
        let r = base_r * radial;

        let (sin_th, cos_th) = theta.sin_cos();
        let (nx, ny, nz) = normalize3(cos_th, 0.08, sin_th);
        let bark_tone = (0.45 + 0.35 * (theta * 11.0).sin() * 0.5 + rng.range(-0.18, 0.18))
            .clamp(0.0, 1.0);

        points.push(TreePoint {
            x: r * cos_th,
            y,
            z: r * sin_th,
            nx,
            ny,
            nz,
            kind: PointKind::Trunk,
            palette_idx: 0,
            shade_param: bark_tone,
            phase: 0.0,
        });
    }
}

fn generate_base_snow(rng: &mut Rng, count: usize, points: &mut Vec<TreePoint>) {
    for _ in 0..count {
        let theta = rng.range(0.0, TAU);
        // Plush compact mounded snow ring surrounding the trunk base (dense with zero gaps)
        let r = 0.05 + 0.59 * rng.next_f32().sqrt();
        let mound = 0.072 * (1.0 - (r / 0.66).clamp(0.0, 1.0)).powf(1.35);
        let ripple = 0.010 * (theta * 4.0 + r * 6.0).sin() * (1.0 - r * 0.7);
        let y = -1.00 + mound + ripple + rng.range(-0.006, 0.006);

        let (sin_th, cos_th) = theta.sin_cos();
        let (nx, ny, nz) = normalize3(cos_th * 0.25, 0.95, sin_th * 0.25);
        let radial_fade = (1.0 - (r / 0.66)).clamp(0.0, 1.0);

        points.push(TreePoint {
            x: r * cos_th,
            y,
            z: r * sin_th,
            nx,
            ny,
            nz,
            kind: PointKind::BaseSnow,
            palette_idx: 0,
            shade_param: (0.42 + 0.52 * radial_fade + rng.range(-0.08, 0.08)).clamp(0.0, 1.0),
            phase: rng.range(0.0, TAU),
        });
    }
}

fn generate_garlands(
    rng: &mut Rng,
    bulb_count: usize,
    pts_per_bulb: usize,
    points: &mut Vec<TreePoint>,
    glows: &mut Vec<GlowEmitter>,
) {
    // Graceful spiral string of crisp spaced fairy-light micro-bulbs so foliage shines through cleanly
    let turns = 5.5f32;
    let bulb_offsets: [(f32, f32, f32); 7] = [
        (0.0, 0.0, 0.0),
        (0.011, 0.0, 0.0),
        (-0.011, 0.0, 0.0),
        (0.0, 0.011, 0.0),
        (0.0, -0.011, 0.0),
        (0.0, 0.0, 0.011),
        (0.0, 0.0, -0.011),
    ];

    for i in 0..bulb_count {
        let frac = (i as f32 + 0.5) / (bulb_count as f32);
        // More bulbs on the wider lower boughs for even visual spacing
        let t = 0.05 + 0.87 * (1.0 - (1.0 - frac).powf(0.72));
        let theta = frac * turns * TAU;

        let (surf_r, droop) = canopy_surface(t, theta);
        let sag = 0.014 * (theta * 4.0).sin().abs();
        let r = surf_r + 0.018;
        let y = CANOPY_Y_MIN + t * (CANOPY_Y_MAX - CANOPY_Y_MIN) - droop - sag;

        let (sin_th, cos_th) = theta.sin_cos();
        let cx = r * cos_th;
        let cz = r * sin_th;
        let (nx, ny, nz) = normalize3(cos_th, 0.25, sin_th);

        let color_slot = (i % 3) as u8;
        let phase = frac * TAU * 3.5 + rng.range(-0.15, 0.15);

        for k in 0..pts_per_bulb {
            let (ox, oy, oz) = bulb_offsets[k % bulb_offsets.len()];
            points.push(TreePoint {
                x: cx + ox,
                y: y + oy,
                z: cz + oz,
                nx,
                ny,
                nz,
                kind: PointKind::Garland,
                palette_idx: color_slot,
                shade_param: if k == 0 { 1.0 } else { 0.72 },
                phase,
            });
        }

        // Subtle warm glow on every other fairy-light bulb
        if i % 2 == 0 {
            glows.push(GlowEmitter {
                x: cx,
                y,
                z: cz,
                kind: GlowKind::Garland,
                palette_idx: color_slot,
                phase,
                radius: 0.068,
                intensity: 0.40,
            });
        }
    }
}

fn generate_ornaments(
    rng: &mut Rng,
    sphere_count: usize,
    pts_per_sphere: usize,
    points: &mut Vec<TreePoint>,
    glows: &mut Vec<GlowEmitter>,
) {
    let golden_angle = PI * (3.0 - 5.0f32.sqrt());

    for idx in 0..sphere_count {
        let frac = (idx as f32 + 0.5) / (sphere_count as f32);
        // Even distribution across outer branches, tapering delicately near the top
        let t = 0.06 + 0.80 * (1.0 - (1.0 - frac).powf(0.68));
        let theta = idx as f32 * golden_angle + rng.range(-0.10, 0.10);

        let (surf_r, droop) = canopy_surface(t, theta);
        let bauble_r = rng.range(0.038, 0.050) * (1.0 - 0.22 * t);
        let r = surf_r + bauble_r * 0.42;
        let cy = CANOPY_Y_MIN + t * (CANOPY_Y_MAX - CANOPY_Y_MIN) - droop - 0.010;

        let (sin_th, cos_th) = theta.sin_cos();
        let cx = r * cos_th;
        let cz = r * sin_th;

        let palette_idx = (idx % 4) as u8;
        let phase = rng.range(0.0, TAU);

        // Fibonacci sphere sampling for crisp 3D glossy baubles
        for j in 0..pts_per_sphere {
            let k = (j as f32 + 0.5) / (pts_per_sphere as f32);
            let phi = (1.0 - 2.0 * k).acos();
            let lam = j as f32 * golden_angle;

            let nx = phi.sin() * lam.cos();
            let ny = phi.cos();
            let nz = phi.sin() * lam.sin();

            points.push(TreePoint {
                x: cx + nx * bauble_r,
                y: cy + ny * bauble_r,
                z: cz + nz * bauble_r,
                nx,
                ny,
                nz,
                kind: PointKind::Ornament,
                palette_idx,
                shade_param: 1.0,
                phase,
            });
        }

        glows.push(GlowEmitter {
            x: cx,
            y: cy,
            z: cz,
            kind: GlowKind::Ornament,
            palette_idx,
            phase,
            radius: bauble_r * 2.55,
            intensity: 0.56,
        });
    }
}

fn generate_golden_star(
    rng: &mut Rng,
    count: usize,
    points: &mut Vec<TreePoint>,
    glows: &mut Vec<GlowEmitter>,
) {
    let r_out = 0.175f32;
    let r_in = 0.072f32;
    let depth = 0.058f32;

    // 10 perimeter vertices around a 5-pointed star (top point straight up at PI/2)
    let mut ring = [(0.0f32, 0.0f32); 10];
    for (i, slot) in ring.iter_mut().enumerate() {
        let angle = PI * 0.5 + (i as f32) * (PI / 5.0);
        let rad = if i % 2 == 0 { r_out } else { r_in };
        *slot = (rad * angle.cos(), rad * angle.sin());
    }

    // Build two orthogonal intersecting 3D stars (0° and 90° around Y) so the golden star
    // keeps an unmistakable 5-pointed volumetric silhouette from EVERY 360° rotation angle!
    let per_plane = count / 2;
    for plane in 0..2 {
        let plane_budget = if plane == 1 {
            count - per_plane
        } else {
            per_plane
        };
        let edge_budget = plane_budget / 4;
        let facet_budget = plane_budget - edge_budget;

        let map_plane = |x: f32, y: f32, z: f32| -> (f32, f32, f32) {
            if plane == 0 {
                (x, y, z)
            } else {
                // Rotate 90° around Y
                (z, y, -x)
            }
        };

        // 1) Crisp golden ridge & perimeter edges
        for i in 0..edge_budget {
            let seg = i % 20;
            let t = rng.next_f32();
            let (lx, ly, lz, lnx, lny, lnz) = if seg < 10 {
                let a = ring[seg];
                let b = ring[(seg + 1) % 10];
                let x = a.0 + (b.0 - a.0) * t;
                let y = a.1 + (b.1 - a.1) * t;
                let (nx, ny, nz) = normalize3(x, y, 0.45);
                (x, y, 0.0, nx, ny, nz)
            } else {
                let idx = seg - 10;
                let tip = ring[(idx % 5) * 2];
                let z_sign = if idx < 5 { 1.0 } else { -1.0 };
                let x = tip.0 * t;
                let y = tip.1 * t;
                let z = depth * z_sign * (1.0 - t);
                let (nx, ny, nz) = normalize3(tip.0 * 0.3, tip.1 * 0.3, z_sign);
                (x, y, z, nx, ny, nz)
            };

            let (px, py, pz) = map_plane(lx, ly, lz);
            let (nx, ny, nz) = map_plane(lnx, lny, lnz);
            points.push(TreePoint {
                x: px,
                y: STAR_CENTER_Y + py,
                z: pz,
                nx,
                ny,
                nz,
                kind: PointKind::Star,
                palette_idx: 0,
                shade_param: 1.0,
                phase: rng.range(0.0, TAU),
            });
        }

        // 2) 20 beveled triangular facets per star plane
        let per_facet = (facet_budget / 20).max(1);
        let mut emitted = 0usize;
        for side in 0..2 {
            let z_apex = if side == 0 { depth } else { -depth };
            for i in 0..10 {
                let b = ring[i];
                let c = ring[(i + 1) % 10];

                let ab = (b.0, b.1, -z_apex);
                let ac = (c.0, c.1, -z_apex);
                let mut lnx = ab.1 * ac.2 - ab.2 * ac.1;
                let mut lny = ab.2 * ac.0 - ab.0 * ac.2;
                let mut lnz = ab.0 * ac.1 - ab.1 * ac.0;
                if lnz * z_apex < 0.0 {
                    lnx = -lnx;
                    lny = -lny;
                    lnz = -lnz;
                }
                let (lnx, lny, lnz) = normalize3(lnx, lny, lnz);
                let (nx, ny, nz) = map_plane(lnx, lny, lnz);

                let facet_pts = if side == 1 && i == 9 {
                    facet_budget.saturating_sub(emitted)
                } else {
                    per_facet
                };

                for _ in 0..facet_pts {
                    let mut u = rng.next_f32();
                    let mut v = rng.next_f32();
                    if u + v > 1.0 {
                        u = 1.0 - u;
                        v = 1.0 - v;
                    }
                    let w = 1.0 - u - v;
                    let lx = u * b.0 + v * c.0;
                    let ly = u * b.1 + v * c.1;
                    let lz = w * z_apex;

                    let dist = (lx * lx + ly * ly).sqrt() / r_out;
                    let core_bias = (1.0 - dist * 0.50).clamp(0.45, 1.0);
                    let (px, py, pz) = map_plane(lx, ly, lz);

                    points.push(TreePoint {
                        x: px,
                        y: STAR_CENTER_Y + py,
                        z: pz,
                        nx,
                        ny,
                        nz,
                        kind: PointKind::Star,
                        palette_idx: 0,
                        shade_param: core_bias,
                        phase: (i as f32) * 0.62,
                    });
                    emitted += 1;
                }
            }
        }
    }

    // Radiant golden core halo + sparkling golden tip glints
    glows.push(GlowEmitter {
        x: 0.0,
        y: STAR_CENTER_Y,
        z: 0.0,
        kind: GlowKind::StarCore,
        palette_idx: 0,
        phase: 0.0,
        radius: 0.30,
        intensity: 0.92,
    });

    for i in 0..5 {
        let tip = ring[i * 2];
        glows.push(GlowEmitter {
            x: tip.0,
            y: STAR_CENTER_Y + tip.1,
            z: 0.0,
            kind: GlowKind::StarTip,
            palette_idx: 0,
            phase: i as f32 * 1.25,
            radius: 0.12,
            intensity: 0.48,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_point_cloud_meets_minimum_requirement() {
        let model = TreeModel::generate(DEFAULT_POINT_COUNT);
        assert!(
            model.point_count() >= MIN_POINT_COUNT,
            "Expected at least {} points, got {}",
            MIN_POINT_COUNT,
            model.point_count()
        );
        assert!(model.star_count >= 700);
        assert!(model.ornament_count >= 1000);
        assert!(model.garland_count >= 500);
        assert!(!model.glows.is_empty());
    }

    #[test]
    fn exact_15500_threshold_produces_at_least_15500_points() {
        let model = TreeModel::generate(15_500);
        assert!(model.point_count() >= 15_500);
    }
}
