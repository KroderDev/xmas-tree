use crate::color::ThemeId;
use crate::i18n::Lang;
use crate::renderer::RenderMode;
use crate::tree::{DEFAULT_POINT_COUNT, MIN_POINT_COUNT};

pub const MIN_FPS: u32 = 1;
pub const MAX_FPS: u32 = 60;
pub const DEFAULT_FPS: u32 = 60;

#[derive(Debug, Clone)]
pub enum WelcomeSource {
    /// Native fast Linux / CachyOS / server system-info panel
    SystemInfo,
    /// Use the existing Fastfetch panel without its logo, or fall back to system info
    Fastfetch { config: Option<String> },
    /// Display contents of a MOTD file (e.g. /etc/motd)
    MotdFile(String),
    /// Run a command once (e.g. "fastfetch --logo none") and show its output alongside the tree
    Command(String),
    /// Read custom welcome/MOTD text from piped stdin
    Stdin,
    /// No side panel — pure 3D tree
    None,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub lang: Lang,
    pub theme: ThemeId,
    pub render_mode: RenderMode,
    pub fps: u32,
    pub points: usize,
    pub snow: bool,
    pub snow_flakes: usize,
    pub speed: f32,
    pub fullscreen: bool,
    pub banner: bool,
    pub banner_shell: Option<String>,
    pub banner_login_shell: bool,
    pub height: Option<usize>,
    pub duration: Option<f32>,
    pub exit_on_key: bool,
    pub once: bool,
    pub show_footer: bool,
    pub show_stats: bool,
    pub show_ip: bool,
    pub title: Option<String>,
    pub motd_extra: Vec<String>,
    pub welcome_source: WelcomeSource,
    /// Optional forced dimensions (useful for scripted snapshots / testing)
    pub force_cols: Option<usize>,
    pub force_rows: Option<usize>,
    pub initial_angle: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            lang: Lang::detect(),
            theme: ThemeId::Frost,
            render_mode: RenderMode::HalfBlock,
            fps: DEFAULT_FPS,
            points: DEFAULT_POINT_COUNT,
            snow: true,
            snow_flakes: 165,
            speed: 0.72, // rad/sec smooth continuous rotation (~8.7s per full turn)
            fullscreen: false,
            banner: false,
            banner_shell: None,
            banner_login_shell: false,
            height: None,
            duration: None,
            exit_on_key: false,
            once: false,
            show_footer: true,
            show_stats: false,
            show_ip: false,
            title: None,
            motd_extra: Vec::new(),
            welcome_source: WelcomeSource::SystemInfo,
            force_cols: None,
            force_rows: None,
            initial_angle: 0.35,
        }
    }
}

pub enum ParseOutcome {
    Run(Config),
    Help(Lang),
    Version,
}

impl Config {
    pub fn parse_args<I>(args: I) -> Result<ParseOutcome, String>
    where
        I: IntoIterator<Item = String>,
    {
        let collected: Vec<String> = args.into_iter().collect();
        let default_lang = Lang::detect();
        // Pre-scan for -l/--lang so --help and any CLI validation error honor the requested language
        let lang = prescan_lang(&collected).unwrap_or(default_lang);

        let mut cfg = Config {
            lang,
            theme: detect_default_theme(),
            ..Config::default()
        };

        let mut iter = collected.into_iter().skip(1);
        while let Some(raw_arg) = iter.next() {
            // Support both `--flag value` and `--flag=value` (and `-F=30`)
            let (flag, inline_val) = match raw_arg.split_once('=') {
                Some((k, v)) if k.starts_with('-') => (k, Some(v.to_string())),
                _ => (raw_arg.as_str(), None),
            };

            let mut take_val = |name: &str| -> Result<String, String> {
                if let Some(v) = inline_val.clone() {
                    Ok(v)
                } else {
                    iter.next().ok_or_else(|| match cfg.lang {
                        Lang::Es => format!("La opción {} requiere un valor.", name),
                        Lang::En => format!("Option {} requires a value.", name),
                    })
                }
            };

            match flag {
                "-h" | "--help" => return Ok(ParseOutcome::Help(cfg.lang)),
                "-V" | "--version" => return Ok(ParseOutcome::Version),
                "-l" | "--lang" => {
                    let val = take_val("--lang")?;
                    match Lang::parse_cli(&val) {
                        Ok(Some(explicit)) => cfg.lang = explicit,
                        Ok(None) => cfg.lang = default_lang,
                        Err(()) => {
                            return Err(match cfg.lang {
                                Lang::Es => format!(
                                    "Idioma desconocido '{}'. Usa: auto, es, o en.",
                                    val
                                ),
                                Lang::En => {
                                    format!("Unknown language '{}'. Use: auto, es, or en.", val)
                                }
                            });
                        }
                    }
                }
                "-t" | "--theme" => {
                    let val = take_val("--theme")?;
                    cfg.theme = ThemeId::from_str(&val).ok_or_else(|| match cfg.lang {
                        Lang::Es => format!(
                            "Tema desconocido '{}'. Usa: classic (1), frost/cachyos (2), o neon (3).",
                            val
                        ),
                        Lang::En => format!(
                            "Unknown theme '{}'. Use: classic (1), frost/cachyos (2), or neon (3).",
                            val
                        ),
                    })?;
                }
                "-r" | "--render" => {
                    let val = take_val("--render")?;
                    cfg.render_mode = RenderMode::from_str(&val).ok_or_else(|| match cfg.lang {
                        Lang::Es => format!(
                            "Modo de render desconocido '{}'. Usa: halfblock o braille.",
                            val
                        ),
                        Lang::En => format!(
                            "Unknown render mode '{}'. Use: halfblock or braille.",
                            val
                        ),
                    })?;
                }
                "-F" | "--fps" => {
                    let val = take_val("--fps")?;
                    let fps: u32 = val.parse().map_err(|_| invalid_val(cfg.lang, "--fps", &val))?;
                    if !(MIN_FPS..=MAX_FPS).contains(&fps) {
                        return Err(match cfg.lang {
                            Lang::Es => format!(
                                "--fps debe estar entre {} y {} (recibido: {}).",
                                MIN_FPS, MAX_FPS, fps
                            ),
                            Lang::En => format!(
                                "--fps must be between {} and {} (got: {}).",
                                MIN_FPS, MAX_FPS, fps
                            ),
                        });
                    }
                    cfg.fps = fps;
                }
                "-p" | "--points" => {
                    let val = take_val("--points")?;
                    let pts: usize = val
                        .parse()
                        .map_err(|_| invalid_val(cfg.lang, "--points", &val))?;
                    if pts < MIN_POINT_COUNT {
                        return Err(match cfg.lang {
                            Lang::Es => format!(
                                "--points debe ser al menos {} (recibido: {}).",
                                MIN_POINT_COUNT, pts
                            ),
                            Lang::En => format!(
                                "--points must be at least {} (got: {}).",
                                MIN_POINT_COUNT, pts
                            ),
                        });
                    }
                    cfg.points = pts.min(200_000);
                }
                "--speed" => {
                    let val = take_val("--speed")?;
                    cfg.speed = val
                        .parse()
                        .map_err(|_| invalid_val(cfg.lang, "--speed", &val))?;
                }
                "--flakes" => {
                    let val = take_val("--flakes")?;
                    cfg.snow_flakes = val
                        .parse::<usize>()
                        .map_err(|_| invalid_val(cfg.lang, "--flakes", &val))?
                        .min(2000);
                }
                "--no-snow" => cfg.snow = false,
                "-f" | "--fullscreen" => cfg.fullscreen = true,
                "--inline" => {
                    cfg.fullscreen = false;
                    cfg.banner = false;
                }
                "-b" | "--banner" => cfg.banner = true,
                "--shell" => {
                    cfg.banner = true;
                    cfg.banner_shell = Some(take_val("--shell")?);
                }
                "--login-shell" => {
                    cfg.banner = true;
                    cfg.banner_login_shell = true;
                }
                "-H" | "--height" => {
                    let val = take_val("--height")?;
                    let h: usize = val
                        .parse()
                        .map_err(|_| invalid_val(cfg.lang, "--height", &val))?;
                    cfg.height = Some(h.clamp(10, 120));
                }
                "-d" | "--duration" => {
                    let val = take_val("--duration")?;
                    let secs: f32 = val
                        .parse()
                        .map_err(|_| invalid_val(cfg.lang, "--duration", &val))?;
                    if secs <= 0.0 {
                        return Err(match cfg.lang {
                            Lang::Es => "--duration debe ser mayor que 0.".into(),
                            Lang::En => "--duration must be greater than 0.".into(),
                        });
                    }
                    cfg.duration = Some(secs);
                }
                "--exit-on-key" => cfg.exit_on_key = true,
                "--once" | "--snapshot" => cfg.once = true,
                "--no-footer" | "--clean" => cfg.show_footer = false,
                "--stats" => cfg.show_stats = true,
                "--show-ip" => cfg.show_ip = true,
                "--tree-only" | "--no-welcome" => cfg.welcome_source = WelcomeSource::None,
                "--title" => {
                    cfg.title = Some(take_val("--title")?);
                }
                "--motd" => {
                    cfg.motd_extra.push(take_val("--motd")?);
                }
                "--motd-file" => {
                    let path = take_val("--motd-file")?;
                    cfg.welcome_source = WelcomeSource::MotdFile(path);
                }
                "--fastfetch" => {
                    if !matches!(cfg.welcome_source, WelcomeSource::Fastfetch { .. }) {
                        cfg.welcome_source = WelcomeSource::Fastfetch { config: None };
                    }
                }
                "--fastfetch-config" => {
                    let path = take_val("--fastfetch-config")?;
                    cfg.welcome_source = WelcomeSource::Fastfetch { config: Some(path) };
                }
                "--cmd" => {
                    let cmd = take_val("--cmd")?;
                    cfg.welcome_source = WelcomeSource::Command(cmd);
                }
                "--stdin" => {
                    cfg.welcome_source = WelcomeSource::Stdin;
                }
                "--cols" => {
                    let val = take_val("--cols")?;
                    cfg.force_cols = Some(
                        val.parse::<usize>()
                            .map_err(|_| invalid_val(cfg.lang, "--cols", &val))?
                            .clamp(20, 400),
                    );
                }
                "--rows" => {
                    let val = take_val("--rows")?;
                    cfg.force_rows = Some(
                        val.parse::<usize>()
                            .map_err(|_| invalid_val(cfg.lang, "--rows", &val))?
                            .clamp(10, 200),
                    );
                }
                "--angle" => {
                    let val = take_val("--angle")?;
                    cfg.initial_angle = val
                        .parse()
                        .map_err(|_| invalid_val(cfg.lang, "--angle", &val))?;
                }
                other => {
                    return Err(match cfg.lang {
                        Lang::Es => format!(
                            "Argumento desconocido '{}'. Ejecuta --help para ver las opciones.",
                            other
                        ),
                        Lang::En => format!(
                            "Unknown argument '{}'. Run --help to see available options.",
                            other
                        ),
                    });
                }
            }
        }

        Ok(ParseOutcome::Run(cfg))
    }
}

fn prescan_lang(args: &[String]) -> Option<Lang> {
    let mut found = None;
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if let Some((k, v)) = arg.split_once('=') {
            if k == "-l" || k == "--lang" {
                if let Ok(Some(l)) = Lang::parse_cli(v) {
                    found = Some(l);
                }
            }
        } else if (arg == "-l" || arg == "--lang") && i + 1 < args.len() {
            if let Ok(Some(l)) = Lang::parse_cli(&args[i + 1]) {
                found = Some(l);
            }
            i += 1;
        }
        i += 1;
    }
    found
}

fn invalid_val(lang: Lang, flag: &str, val: &str) -> String {
    match lang {
        Lang::Es => format!("Valor inválido para {}: '{}'", flag, val),
        Lang::En => format!("Invalid value for {}: '{}'", flag, val),
    }
}

fn detect_default_theme() -> ThemeId {
    if let Ok(os_release) = std::fs::read_to_string("/etc/os-release") {
        let lower = os_release.to_ascii_lowercase();
        if lower.contains("cachyos") {
            return ThemeId::Frost;
        }
    }
    ThemeId::Classic
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Config, String> {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        match Config::parse_args(owned)? {
            ParseOutcome::Run(cfg) => Ok(cfg),
            _ => Err("expected Run".into()),
        }
    }

    #[test]
    fn fps_flag_supports_short_long_and_equals_syntax() {
        assert_eq!(parse(&["xmas-tree", "--fps", "30"]).unwrap().fps, 30);
        assert_eq!(parse(&["xmas-tree", "--fps=24"]).unwrap().fps, 24);
        assert_eq!(parse(&["xmas-tree", "-F", "15"]).unwrap().fps, 15);
        assert_eq!(parse(&["xmas-tree", "-F=60"]).unwrap().fps, 60);
    }

    #[test]
    fn fps_flag_validates_bounds_1_to_60() {
        assert!(parse(&["xmas-tree", "--fps", "0"]).is_err());
        assert!(parse(&["xmas-tree", "--fps", "61"]).is_err());
        assert!(parse(&["xmas-tree", "--fps", "abc"]).is_err());
    }

    #[test]
    fn lang_flag_overrides_and_localizes_help_and_errors() {
        assert_eq!(parse(&["xmas-tree", "--lang", "es"]).unwrap().lang, Lang::Es);
        assert_eq!(parse(&["xmas-tree", "-l=en"]).unwrap().lang, Lang::En);

        let help_en = Config::parse_args(
            ["xmas-tree", "--help", "--lang", "en"]
                .into_iter()
                .map(String::from),
        );
        assert!(matches!(help_en, Ok(ParseOutcome::Help(Lang::En))));

        let err_en = parse(&["xmas-tree", "--fps", "99", "--lang", "en"]).unwrap_err();
        assert!(err_en.contains("must be between"));

        let err_es = parse(&["xmas-tree", "--fps", "99", "--lang", "es"]).unwrap_err();
        assert!(err_es.contains("debe estar entre"));
    }

    #[test]
    fn show_ip_is_opt_in_by_default() {
        assert!(!parse(&["xmas-tree"]).unwrap().show_ip);
        assert!(parse(&["xmas-tree", "--show-ip"]).unwrap().show_ip);
    }

    #[test]
    fn banner_flags_configure_live_shell_wrapper() {
        let cfg = parse(&["xmas-tree", "--banner", "--fps", "24"]).unwrap();
        assert!(cfg.banner);
        assert_eq!(cfg.fps, 24);
        assert!(!cfg.banner_login_shell);

        let cfg2 = parse(&["xmas-tree", "--login-shell", "--shell=/bin/bash"]).unwrap();
        assert!(cfg2.banner);
        assert!(cfg2.banner_login_shell);
        assert_eq!(cfg2.banner_shell.as_deref(), Some("/bin/bash"));
    }
}
