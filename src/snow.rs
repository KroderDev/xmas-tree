use std::f32::consts::TAU;

use crate::tree::Rng;

#[derive(Debug, Clone, Copy)]
pub struct Snowflake {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub vy: f32,
    pub sway_amp: f32,
    pub sway_freq: f32,
    pub phase: f32,
    pub size: u8, // 1 = delicate flake, 2 = bright near flake
    pub brightness: f32,
}

/// 3D depth-layered snowfall field surrounding the tree so flakes drift naturally
/// both behind and in front of the branches via the Z-buffer.
pub struct SnowField {
    pub flakes: Vec<Snowflake>,
    rng: Rng,
    x_bound: f32,
    y_min: f32,
    y_max: f32,
    z_min: f32,
    z_max: f32,
}

impl SnowField {
    pub fn new(count: usize) -> Self {
        let mut rng = Rng::new(0x5A0F_1A4E_9876_5432);
        let x_bound = 1.65;
        let y_min = -1.18;
        let y_max = 1.32;
        let z_min = -1.25;
        let z_max = 1.25;

        let mut flakes = Vec::with_capacity(count);
        for _ in 0..count {
            flakes.push(Self::spawn_flake(
                &mut rng,
                x_bound,
                y_min,
                y_max,
                z_min,
                z_max,
                false,
            ));
        }

        Self {
            flakes,
            rng,
            x_bound,
            y_min,
            y_max,
            z_min,
            z_max,
        }
    }

    fn spawn_flake(
        rng: &mut Rng,
        x_bound: f32,
        y_min: f32,
        y_max: f32,
        z_min: f32,
        z_max: f32,
        at_top: bool,
    ) -> Snowflake {
        let z = rng.range(z_min, z_max);
        // Closer flakes (negative z) fall slightly faster and look slightly larger/brighter
        let nearness = ((z_max - z) / (z_max - z_min)).clamp(0.0, 1.0);
        let y = if at_top {
            y_max + rng.range(0.0, 0.12)
        } else {
            rng.range(y_min, y_max)
        };

        Snowflake {
            x: rng.range(-x_bound, x_bound),
            y,
            z,
            vy: 0.22 + 0.26 * nearness + rng.range(0.0, 0.08),
            sway_amp: 0.08 + 0.14 * rng.next_f32(),
            sway_freq: 0.75 + 1.35 * rng.next_f32(),
            phase: rng.range(0.0, TAU),
            size: if nearness > 0.72 && rng.next_f32() < 0.45 {
                2
            } else {
                1
            },
            brightness: 0.50 + 0.50 * nearness,
        }
    }

    pub fn update(&mut self, dt: f32, elapsed: f32) {
        let wind = 0.09 * (elapsed * 0.42).sin() + 0.04 * (elapsed * 1.13).cos();

        for flake in &mut self.flakes {
            flake.y -= flake.vy * dt;
            let sway = (elapsed * flake.sway_freq + flake.phase).cos() * flake.sway_amp;
            flake.x += (wind + sway) * dt;

            // Wrap horizontally
            if flake.x > self.x_bound {
                flake.x -= self.x_bound * 2.0;
            } else if flake.x < -self.x_bound {
                flake.x += self.x_bound * 2.0;
            }

            // Respawn softly at the top when falling past the floor
            if flake.y < self.y_min {
                *flake = Self::spawn_flake(
                    &mut self.rng,
                    self.x_bound,
                    self.y_min,
                    self.y_max,
                    self.z_min,
                    self.z_max,
                    true,
                );
            }
        }
    }
}
