use crate::i18n::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Self = Self::new(0, 0, 0);
    pub const WHITE: Self = Self::new(255, 255, 255);

    #[inline]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: (self.r as f32 * inv + other.r as f32 * t + 0.5).min(255.0) as u8,
            g: (self.g as f32 * inv + other.g as f32 * t + 0.5).min(255.0) as u8,
            b: (self.b as f32 * inv + other.b as f32 * t + 0.5).min(255.0) as u8,
        }
    }

    #[inline]
    pub fn scale(self, factor: f32) -> Self {
        let f = factor.max(0.0);
        Self {
            r: ((self.r as f32 * f) + 0.5).min(255.0) as u8,
            g: ((self.g as f32 * f) + 0.5).min(255.0) as u8,
            b: ((self.b as f32 * f) + 0.5).min(255.0) as u8,
        }
    }

    /// Additive HDR-like glow with soft highlight roll-off toward white so bright
    /// ornaments and the golden star look genuinely luminous instead of clipping flatly.
    #[inline]
    pub fn add_glow(self, glow: Self, intensity: f32) -> Self {
        let k = intensity.max(0.0);
        let r = self.r as f32 + glow.r as f32 * k;
        let g = self.g as f32 + glow.g as f32 * k;
        let b = self.b as f32 + glow.b as f32 * k;
        let max_c = r.max(g).max(b);
        if max_c > 255.0 {
            // Preserve luminous warmth by bleeding excess into other channels gently
            let excess = (max_c - 255.0) * 0.35;
            Self {
                r: (r + excess * 0.5).min(255.0) as u8,
                g: (g + excess * 0.5).min(255.0) as u8,
                b: (b + excess * 0.5).min(255.0) as u8,
            }
        } else {
            Self {
                r: r as u8,
                g: g as u8,
                b: b as u8,
            }
        }
    }

    #[inline]
    pub fn luminance(self) -> f32 {
        0.2126 * self.r as f32 + 0.7152 * self.g as f32 + 0.0722 * self.b as f32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeId {
    Classic,
    Frost,
    Neon,
}

impl ThemeId {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "1" | "classic" | "clasico" | "clásico" | "tradicional" | "christmas" => {
                Some(Self::Classic)
            }
            "2" | "frost" | "nordic" | "nordico" | "nórdico" | "cachy" | "cachyos" | "escarcha" => {
                Some(Self::Frost)
            }
            "3" | "neon" | "neón" | "cyber" | "cyberpunk" | "aurora" => Some(Self::Neon),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Classic => Self::Frost,
            Self::Frost => Self::Neon,
            Self::Neon => Self::Classic,
        }
    }

    pub fn palette(self) -> &'static Theme {
        match self {
            Self::Classic => &THEME_CLASSIC,
            Self::Frost => &THEME_FROST,
            Self::Neon => &THEME_NEON,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub id: ThemeId,

    // Foliage 3-stop depth gradient (deep inner shadow -> mid pine -> sunlit/frosted tip)
    pub foliage_inner: Rgb,
    pub foliage_mid: Rgb,
    pub foliage_tip: Rgb,
    pub foliage_rim: Rgb,

    // Trunk bark gradient
    pub trunk_dark: Rgb,
    pub trunk_light: Rgb,

    // Snowy base pedestal
    pub base_snow_shadow: Rgb,
    pub base_snow_bright: Rgb,

    // Luminous 3D ornaments (4 vibrant colors per theme)
    pub ornaments: [Rgb; 4],

    // Helical fairy-light garland (3 alternating luminous tones)
    pub garland_lights: [Rgb; 3],

    // Golden star (always unmistakably golden, tuned harmoniously to each theme)
    pub star_core: Rgb,
    pub star_gold: Rgb,
    pub star_halo: Rgb,

    // Animated snowfall
    pub snow_far: Rgb,
    pub snow_near: Rgb,

    // Welcome / MOTD side-panel styling
    pub ui_border: Rgb,
    pub ui_title: Rgb,
    pub ui_subtitle: Rgb,
    pub ui_label: Rgb,
    pub ui_value: Rgb,
    pub ui_muted: Rgb,
    pub ui_bar_fill: Rgb,
    pub ui_bar_warn: Rgb,
    pub ui_bar_empty: Rgb,
    pub ui_swatches: [Rgb; 6],
}

impl Theme {
    #[inline]
    pub fn name(&self, lang: Lang) -> &'static str {
        lang.theme_name(self.id)
    }
}

/// Tema 1: Clásico Navideño — Pino esmeralda profundo, esferas rubí/oro/zafiro y luces cálidas.
pub const THEME_CLASSIC: Theme = Theme {
    id: ThemeId::Classic,
    foliage_inner: Rgb::new(8, 34, 18),
    foliage_mid: Rgb::new(20, 106, 48),
    foliage_tip: Rgb::new(62, 174, 88),
    foliage_rim: Rgb::new(136, 218, 140),
    trunk_dark: Rgb::new(62, 34, 16),
    trunk_light: Rgb::new(128, 78, 42),
    base_snow_shadow: Rgb::new(112, 142, 174),
    base_snow_bright: Rgb::new(236, 246, 255),
    ornaments: [
        Rgb::new(255, 36, 62),  // Rubí luminoso
        Rgb::new(255, 206, 44), // Oro cálido
        Rgb::new(48, 148, 255), // Zafiro brillante
        Rgb::new(255, 86, 142), // Carmín rosado
    ],
    garland_lights: [
        Rgb::new(255, 224, 126), // Bombilla cálida
        Rgb::new(255, 168, 50),  // Ámbar festivo
        Rgb::new(255, 96, 108),  // Destello rubí
    ],
    star_core: Rgb::new(255, 252, 208),
    star_gold: Rgb::new(255, 206, 36),
    star_halo: Rgb::new(255, 152, 12),
    snow_far: Rgb::new(116, 144, 178),
    snow_near: Rgb::new(242, 249, 255),
    ui_border: Rgb::new(42, 138, 78),
    ui_title: Rgb::new(255, 212, 72),
    ui_subtitle: Rgb::new(138, 216, 154),
    ui_label: Rgb::new(255, 196, 88),
    ui_value: Rgb::new(236, 242, 240),
    ui_muted: Rgb::new(130, 152, 144),
    ui_bar_fill: Rgb::new(56, 186, 102),
    ui_bar_warn: Rgb::new(255, 174, 54),
    ui_bar_empty: Rgb::new(44, 62, 54),
    ui_swatches: [
        Rgb::new(22, 108, 52),
        Rgb::new(66, 178, 92),
        Rgb::new(255, 42, 68),
        Rgb::new(255, 212, 52),
        Rgb::new(56, 152, 255),
        Rgb::new(236, 245, 255),
    ],
};

/// Tema 2: Nórdico / CachyOS — Pino escarchado turquesa-cian, adornos glaciales y estrella oro champán.
pub const THEME_FROST: Theme = Theme {
    id: ThemeId::Frost,
    foliage_inner: Rgb::new(6, 36, 48),
    foliage_mid: Rgb::new(14, 118, 122),
    foliage_tip: Rgb::new(72, 214, 206),
    foliage_rim: Rgb::new(186, 248, 248),
    trunk_dark: Rgb::new(54, 50, 62),
    trunk_light: Rgb::new(108, 100, 116),
    base_snow_shadow: Rgb::new(96, 156, 186),
    base_snow_bright: Rgb::new(228, 252, 255),
    ornaments: [
        Rgb::new(0, 245, 212),   // CachyOS turquesa
        Rgb::new(64, 188, 255),  // Hielo zafiro
        Rgb::new(186, 134, 255), // Amatista boreal
        Rgb::new(255, 214, 96),  // Dorado ártico
    ],
    garland_lights: [
        Rgb::new(112, 244, 255), // Cian glaciar
        Rgb::new(228, 250, 255), // Blanco cristal
        Rgb::new(255, 220, 118), // Destello oro
    ],
    star_core: Rgb::new(255, 252, 214),
    star_gold: Rgb::new(255, 212, 66),
    star_halo: Rgb::new(255, 174, 34),
    snow_far: Rgb::new(106, 168, 196),
    snow_near: Rgb::new(240, 252, 255),
    ui_border: Rgb::new(0, 196, 174),
    ui_title: Rgb::new(0, 238, 206),
    ui_subtitle: Rgb::new(142, 224, 255),
    ui_label: Rgb::new(72, 218, 212),
    ui_value: Rgb::new(232, 246, 252),
    ui_muted: Rgb::new(124, 158, 172),
    ui_bar_fill: Rgb::new(0, 220, 196),
    ui_bar_warn: Rgb::new(255, 206, 84),
    ui_bar_empty: Rgb::new(34, 62, 72),
    ui_swatches: [
        Rgb::new(16, 128, 128),
        Rgb::new(0, 245, 212),
        Rgb::new(72, 196, 255),
        Rgb::new(186, 142, 255),
        Rgb::new(255, 218, 86),
        Rgb::new(232, 252, 255),
    ],
};

/// Tema 3: Neón Aurora — Follaje índigo-esmeralda bioluminiscente, adornos magenta/cian/ámbar y estrella solar dorada.
pub const THEME_NEON: Theme = Theme {
    id: ThemeId::Neon,
    foliage_inner: Rgb::new(22, 12, 58),
    foliage_mid: Rgb::new(22, 96, 134),
    foliage_tip: Rgb::new(36, 228, 168),
    foliage_rim: Rgb::new(172, 114, 255),
    trunk_dark: Rgb::new(52, 24, 72),
    trunk_light: Rgb::new(114, 58, 144),
    base_snow_shadow: Rgb::new(98, 82, 162),
    base_snow_bright: Rgb::new(222, 214, 255),
    ornaments: [
        Rgb::new(255, 30, 148), // Magenta neón
        Rgb::new(0, 240, 255),  // Cian eléctrico
        Rgb::new(255, 182, 22), // Ámbar láser
        Rgb::new(176, 84, 255), // Ultravioleta
    ],
    garland_lights: [
        Rgb::new(255, 72, 186), // Pulso magenta
        Rgb::new(58, 242, 255), // Pulso cian
        Rgb::new(255, 216, 62), // Pulso oro
    ],
    star_core: Rgb::new(255, 248, 198),
    star_gold: Rgb::new(255, 204, 30),
    star_halo: Rgb::new(255, 132, 14),
    snow_far: Rgb::new(124, 112, 186),
    snow_near: Rgb::new(240, 236, 255),
    ui_border: Rgb::new(178, 88, 255),
    ui_title: Rgb::new(255, 72, 178),
    ui_subtitle: Rgb::new(62, 240, 255),
    ui_label: Rgb::new(0, 232, 255),
    ui_value: Rgb::new(242, 236, 255),
    ui_muted: Rgb::new(144, 132, 178),
    ui_bar_fill: Rgb::new(255, 58, 168),
    ui_bar_warn: Rgb::new(255, 196, 42),
    ui_bar_empty: Rgb::new(52, 36, 84),
    ui_swatches: [
        Rgb::new(42, 238, 172),
        Rgb::new(0, 240, 255),
        Rgb::new(178, 88, 255),
        Rgb::new(255, 34, 152),
        Rgb::new(255, 206, 36),
        Rgb::new(242, 238, 255),
    ],
};
