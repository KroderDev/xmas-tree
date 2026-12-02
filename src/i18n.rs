use crate::color::ThemeId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    /// Parses an explicit `--lang` CLI value (`auto`, `es`, `en`, or locale tag like `es_ES.UTF-8`).
    /// Returns `Ok(None)` for `"auto"`, `Ok(Some(lang))` for explicit language, or `Err` if unrecognized.
    pub fn parse_cli(s: &str) -> Result<Option<Self>, ()> {
        let trimmed = s.trim().to_ascii_lowercase();
        if trimmed == "auto" {
            return Ok(None);
        }
        if matches!(
            trimmed.as_str(),
            "es" | "esp" | "spanish" | "español" | "espanol"
        ) {
            return Ok(Some(Self::Es));
        }
        if matches!(trimmed.as_str(), "en" | "eng" | "english" | "inglés" | "ingles") {
            return Ok(Some(Self::En));
        }
        // Accept full POSIX/BCP-47 locale tags like `es_MX.UTF-8` or `en-US`
        match primary_tag(&trimmed) {
            Some("es") => Ok(Some(Self::Es)),
            Some("en") => Ok(Some(Self::En)),
            _ => Err(()),
        }
    }

    /// Detects user language preference from standard POSIX/GNU environment variables
    /// (`LC_ALL`, `LANGUAGE`, `LC_MESSAGES`, `LANG`), supporting Spanish (`es`) with English (`en`) fallback.
    pub fn detect() -> Self {
        let lc_all = std::env::var("LC_ALL").ok();
        let language = std::env::var("LANGUAGE").ok();
        let lc_messages = std::env::var("LC_MESSAGES").ok();
        let lang = std::env::var("LANG").ok();
        Self::detect_from_env(
            lc_all.as_deref(),
            language.as_deref(),
            lc_messages.as_deref(),
            lang.as_deref(),
        )
    }

    pub fn detect_from_env(
        lc_all: Option<&str>,
        language: Option<&str>,
        lc_messages: Option<&str>,
        lang: Option<&str>,
    ) -> Self {
        // 1. LC_ALL overrides everything per POSIX (including forcing C/POSIX -> English)
        if let Some(val) = non_empty(lc_all) {
            return match parse_locale_supported(val) {
                Some(l) => l,
                None => Self::En,
            };
        }

        // 2. GNU gettext LANGUAGE preference list (e.g. "es_ES:es:en_US") unless LANG is C/POSIX
        let lang_is_c = non_empty(lang).is_some_and(is_c_locale);
        if !lang_is_c {
            if let Some(list) = non_empty(language) {
                for entry in list.split(':') {
                    if let Some(tok) = non_empty(Some(entry)) {
                        if let Some(matched) = parse_locale_supported(tok) {
                            return matched;
                        }
                    }
                }
            }
        }

        // 3. LC_MESSAGES
        if let Some(val) = non_empty(lc_messages) {
            return parse_locale_supported(val).unwrap_or(Self::En);
        }

        // 4. LANG
        if let Some(val) = non_empty(lang) {
            return parse_locale_supported(val).unwrap_or(Self::En);
        }

        // Fallback: English
        Self::En
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Es => Self::En,
            Self::En => Self::Es,
        }
    }

    pub fn theme_name(self, id: ThemeId) -> &'static str {
        match (self, id) {
            (Self::Es, ThemeId::Classic) => "Clásico",
            (Self::Es, ThemeId::Frost) => "Nórdico · CachyOS",
            (Self::Es, ThemeId::Neon) => "Neón Aurora",
            (Self::En, ThemeId::Classic) => "Classic",
            (Self::En, ThemeId::Frost) => "Nordic · CachyOS",
            (Self::En, ThemeId::Neon) => "Neon Aurora",
        }
    }

    pub fn greeting_cachyos(self) -> &'static str {
        match self {
            Self::Es => "Bienvenido a CachyOS · Felices Fiestas",
            Self::En => "Welcome to CachyOS · Happy Holidays",
        }
    }

    pub fn greeting_ssh(self, host: &str) -> String {
        match self {
            Self::Es => format!("Bienvenido a {} · Sesión remota", host),
            Self::En => format!("Welcome to {} · Remote session", host),
        }
    }

    pub fn greeting_local(self, host: &str) -> String {
        match self {
            Self::Es => format!("Bienvenido a {} · Terminal 3D", host),
            Self::En => format!("Welcome to {} · 3D Terminal", host),
        }
    }

    pub fn label_os(self) -> &'static str {
        "OS"
    }

    pub fn label_kernel(self) -> &'static str {
        "Kernel"
    }

    pub fn label_uptime(self) -> &'static str {
        "Uptime"
    }

    pub fn label_cpu(self) -> &'static str {
        "CPU"
    }

    pub fn label_memory(self) -> &'static str {
        match self {
            Self::Es => "Memoria",
            Self::En => "Memory",
        }
    }

    pub fn label_disk(self) -> &'static str {
        match self {
            Self::Es => "Disco /",
            Self::En => "Disk /",
        }
    }

    pub fn label_load(self) -> &'static str {
        match self {
            Self::Es => "Carga",
            Self::En => "Load",
        }
    }

    pub fn label_local_ip(self) -> &'static str {
        match self {
            Self::Es => "IP Local",
            Self::En => "Local IP",
        }
    }

    pub fn label_shell(self) -> &'static str {
        "Shell"
    }

    pub fn cpu_cores_fallback(self, cores: usize) -> String {
        match self {
            Self::Es => format!("{} núcleos", cores),
            Self::En => format!("{} cores", cores),
        }
    }

    pub fn err_read_motd(self, path: &str) -> String {
        match self {
            Self::Es => format!("No se pudo leer {}", path),
            Self::En => format!("Could not read {}", path),
        }
    }

    pub fn err_run_cmd(self, err: &dyn std::fmt::Display) -> String {
        match self {
            Self::Es => format!("Error ejecutando comando: {}", err),
            Self::En => format!("Error running command: {}", err),
        }
    }

    pub fn footer_paused(self) -> &'static str {
        match self {
            Self::Es => " [PAUSA]",
            Self::En => " [PAUSED]",
        }
    }

    pub fn footer_hints(self, paused: bool, fps: u32, render_label: &str) -> String {
        let pause_tag = if paused { self.footer_paused() } else { "" };
        match self {
            Self::Es => format!(
                "{} · {} FPS · [1-3/t] Tema · [r] {} · [s] Nieve · [w] Panel · [q] Salir",
                pause_tag, fps, render_label
            ),
            Self::En => format!(
                "{} · {} FPS · [1-3/t] Theme · [r] {} · [s] Snow · [w] Panel · [q] Quit",
                pause_tag, fps, render_label
            ),
        }
    }

    pub fn help_text(self) -> &'static str {
        match self {
            Self::Es => concat!(
                "xmas-tree v",
                env!("CARGO_PKG_VERSION"),
                " — Árbol 3D nativo de terminal en Rust (TrueColor 24-bit, Z-buffer, hasta 60 FPS)\n\n",
                "USO:\n",
                "  xmas-tree [OPCIONES]\n\n",
                "MODO BIENVENIDA / SERVIDOR / CACHYOS:\n",
                "  (por defecto)          Modo inline junto al panel nativo de información del sistema\n",
                "  -b, --banner           Mantiene el árbol 3D animado arriba mientras escribes en tu shell\n",
                "  --shell <RUTA>         Shell a lanzar en modo --banner (por defecto: $SHELL)\n",
                "  --login-shell          Lanza el shell de --banner como login shell (-l -i)\n",
                "  --fastfetch            Muestra tu panel de Fastfetch junto al árbol animado, sin su logo\n",
                "  --fastfetch-config <RUTA>  Usa Fastfetch con una configuración específica\n",
                "  --title <TEXTO>        Título personalizado de bienvenida\n",
                "  --motd <TEXTO>         Añade una línea de mensaje MOTD (puede repetirse)\n",
                "  --motd-file <RUTA>     Muestra un archivo (p. ej. /etc/motd) junto al árbol 3D\n",
                "  --cmd <COMANDO>        Ejecuta un comando (p. ej. \"fastfetch --logo none\") junto al árbol\n",
                "  --stdin                Lee el texto de bienvenida/MOTD desde stdin (tubería)\n",
                "  --tree-only            Oculta el panel lateral y muestra solo el árbol 3D\n",
                "  -d, --duration <SEG>   Detiene la animación tras N segundos dejando el saludo en pantalla\n",
                "  --exit-on-key          Cierra al pulsar cualquier tecla (ideal para ~/.bashrc / fish)\n",
                "  --once, --snapshot     Imprime un solo fotograma estático y sale (ideal para /etc/update-motd.d)\n",
                "  --show-ip              Muestra la IP de salida en el panel (oculta por defecto)\n",
                "  --no-footer            Oculta la barra inferior de atajos\n\n",
                "GRÁFICOS, RENDIMIENTO E IDIOMA:\n",
                "  -F, --fps <1-60>       FPS objetivo de la animación (por defecto: 60; acepta --fps=30)\n",
                "  -l, --lang <IDIOMA>    Idioma de la interfaz: auto (por defecto), es, en (fallback: en)\n",
                "  -t, --theme <TEMA>     Tema de color: classic (1), frost/cachyos (2), neon (3)\n",
                "  -r, --render <MODO>    Renderizado: halfblock (1x2 TrueColor) o braille (2x4 UHD)\n",
                "  -p, --points <N>       Puntos de la nube 3D (mínimo: 15500, por defecto: 17500)\n",
                "  --speed <RAD/S>        Velocidad de rotación (por defecto: 0.72)\n",
                "  --flakes <N>           Cantidad de copos de nieve 3D (por defecto: 165)\n",
                "  --no-snow              Desactiva la nieve animada\n",
                "  -f, --fullscreen       Pantalla completa en buffer alternativo\n",
                "  --inline               Modo inline en la terminal actual (por defecto)\n",
                "  -H, --height <FILAS>   Altura del bloque inline (auto-adaptativo por defecto)\n",
                "  --stats                Muestra telemetría en vivo (FPS reales/objetivo, puntos, tamaño)\n\n",
                "CONTROLES EN VIVO:\n",
                "  1 / 2 / 3   Cambiar tema (Clásico / Nórdico CachyOS / Neón Aurora)\n",
                "  t           Ciclar tema de colores\n",
                "  r           Alternar HalfBlock TrueColor / Braille UHD\n",
                "  s           Activar / desactivar nieve\n",
                "  w           Mostrar / ocultar panel de bienvenida\n",
                "  l           Cambiar idioma en vivo (ES / EN)\n",
                "  p / Espacio Pausar / reanudar rotación\n",
                "  + / -       Ajustar velocidad de rotación\n",
                "  [ / ]       Reducir / aumentar FPS objetivo en vivo (1..60)\n",
                "  i           Mostrar / ocultar telemetría (FPS y puntos)\n",
                "  q / Esc     Salir limpiamente\n"
            ),
            Self::En => concat!(
                "xmas-tree v",
                env!("CARGO_PKG_VERSION"),
                " — Native Rust 3D terminal tree (24-bit TrueColor, Z-buffer, up to 60 FPS)\n\n",
                "USAGE:\n",
                "  xmas-tree [OPTIONS]\n\n",
                "WELCOME / SERVER / CACHYOS MODE:\n",
                "  (default)              Inline mode beside the native system info panel\n",
                "  -b, --banner           Keep the 3D tree animating live at top while using your shell below\n",
                "  --shell <PATH>         Shell to launch in --banner mode (default: $SHELL)\n",
                "  --login-shell          Launch the --banner shell as a login shell (-l -i)\n",
                "  --fastfetch            Show your Fastfetch panel beside the animated tree, without its logo\n",
                "  --fastfetch-config <PATH>  Use Fastfetch with a specific configuration\n",
                "  --title <TEXT>         Custom welcome title\n",
                "  --motd <TEXT>          Add a custom MOTD line (repeatable)\n",
                "  --motd-file <PATH>     Display a file (e.g. /etc/motd) beside the 3D tree\n",
                "  --cmd <COMMAND>        Run a command (e.g. \"fastfetch --logo none\") beside the tree\n",
                "  --stdin                Read custom welcome/MOTD text from piped stdin\n",
                "  --tree-only            Hide the side panel and render only the 3D tree\n",
                "  -d, --duration <SECS>  Stop animation after N seconds leaving the greeting on screen\n",
                "  --exit-on-key          Exit on any key press (ideal for ~/.bashrc / fish)\n",
                "  --once, --snapshot     Render a single static frame and exit (ideal for /etc/update-motd.d)\n",
                "  --show-ip              Show outbound IP address in the panel (hidden by default)\n",
                "  --no-footer            Hide the bottom shortcut bar\n\n",
                "GRAPHICS, PERFORMANCE & LANGUAGE:\n",
                "  -F, --fps <1-60>       Target animation FPS (default: 60; accepts --fps=30)\n",
                "  -l, --lang <LANG>      UI language: auto (default), es, en (fallback: en)\n",
                "  -t, --theme <THEME>    Color theme: classic (1), frost/cachyos (2), neon (3)\n",
                "  -r, --render <MODE>    Renderer: halfblock (1x2 TrueColor) or braille (2x4 UHD)\n",
                "  -p, --points <N>       3D point cloud size (minimum: 15500, default: 17500)\n",
                "  --speed <RAD/S>        Rotation speed (default: 0.72)\n",
                "  --flakes <N>           Number of 3D snowflakes (default: 165)\n",
                "  --no-snow              Disable animated snow\n",
                "  -f, --fullscreen       Fullscreen mode in alternate screen buffer\n",
                "  --inline               Inline mode in current terminal (default)\n",
                "  -H, --height <ROWS>    Inline block height (auto-adaptive by default)\n",
                "  --stats                Show live telemetry (actual/target FPS, points, width)\n\n",
                "LIVE CONTROLS:\n",
                "  1 / 2 / 3   Switch theme (Classic / Nordic CachyOS / Neon Aurora)\n",
                "  t           Cycle color themes\n",
                "  r           Toggle HalfBlock TrueColor / Braille UHD\n",
                "  s           Toggle animated snow\n",
                "  w           Toggle welcome panel\n",
                "  l           Switch language live (ES / EN)\n",
                "  p / Space   Pause / resume rotation\n",
                "  + / -       Adjust rotation speed\n",
                "  [ / ]       Decrease / increase target FPS live (1..60)\n",
                "  i           Toggle live telemetry (FPS & points)\n",
                "  q / Esc     Quit cleanly\n"
            ),
        }
    }
}

fn non_empty(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty())
}

fn is_c_locale(locale: &str) -> bool {
    let base = locale
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(base.as_str(), "c" | "posix")
}

fn primary_tag(locale: &str) -> Option<&str> {
    let base = locale.split(['.', '@']).next()?.trim();
    let lang = base.split(['_', '-']).next()?.trim();
    if lang.is_empty() { None } else { Some(lang) }
}

fn parse_locale_supported(locale: &str) -> Option<Lang> {
    let lower = locale.trim().to_ascii_lowercase();
    if is_c_locale(&lower) {
        return Some(Lang::En);
    }
    match primary_tag(&lower)? {
        "es" => Some(Lang::Es),
        "en" => Some(Lang::En),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_spanish_from_standard_locale_vars() {
        assert_eq!(
            Lang::detect_from_env(None, None, None, Some("es_ES.UTF-8")),
            Lang::Es
        );
        assert_eq!(
            Lang::detect_from_env(None, None, Some("es_MX.UTF-8"), Some("en_US.UTF-8")),
            Lang::Es
        );
        assert_eq!(
            Lang::detect_from_env(Some("es_AR.UTF-8"), None, None, Some("en_US.UTF-8")),
            Lang::Es
        );
        assert_eq!(
            Lang::detect_from_env(None, Some("fr_FR:es_ES:en_US"), None, Some("en_US.UTF-8")),
            Lang::Es
        );
    }

    #[test]
    fn falls_back_to_english_for_other_or_unset_locales() {
        assert_eq!(Lang::detect_from_env(None, None, None, None), Lang::En);
        assert_eq!(
            Lang::detect_from_env(None, None, None, Some("fr_FR.UTF-8")),
            Lang::En
        );
        assert_eq!(
            Lang::detect_from_env(None, None, None, Some("de_DE.UTF-8")),
            Lang::En
        );
        assert_eq!(
            Lang::detect_from_env(None, Some("ja_JP:de_DE"), None, Some("ja_JP.UTF-8")),
            Lang::En
        );
        assert_eq!(
            Lang::detect_from_env(Some("C.UTF-8"), Some("es_ES"), None, Some("es_ES.UTF-8")),
            Lang::En
        );
        assert_eq!(
            Lang::detect_from_env(None, Some("es_ES"), None, Some("POSIX")),
            Lang::En
        );
    }

    #[test]
    fn parses_cli_language_values() {
        assert_eq!(Lang::parse_cli("auto"), Ok(None));
        assert_eq!(Lang::parse_cli("es"), Ok(Some(Lang::Es)));
        assert_eq!(Lang::parse_cli("es_CO.UTF-8"), Ok(Some(Lang::Es)));
        assert_eq!(Lang::parse_cli("en"), Ok(Some(Lang::En)));
        assert_eq!(Lang::parse_cli("en-GB"), Ok(Some(Lang::En)));
        assert!(Lang::parse_cli("fr").is_err());
    }
}
