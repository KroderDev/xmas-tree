# xmas-tree

<p align="center">
  <img src="assets/demo.gif" alt="xmas-tree live 3D terminal greeting on Debian 13 (trixie)" width="840" />
</p>

Árbol navideño tridimensional nativo de terminal escrito en **Rust**, optimizado hasta **60 FPS** con **TrueColor ANSI de 24 bits**, diseñado para integrarse junto al mensaje de bienvenida de un servidor Linux o una terminal moderna estilo **CachyOS**.

> Native Rust 3D terminal Christmas tree (`17,500+` points, Z-buffer, 24-bit TrueColor, animated 3D snow, 3 themes, up to 60 FPS, automatic `es`/`en` i18n, and live non-blocking shell banner mode).

## Características

- **Árbol 3D en rotación continua:** geometría volumétrica de 7 niveles de ramas de abeto, tronco esculpido y montículo nevado.
- **Nube de ≥ 15.500 puntos con Z-buffer:** **17.500 puntos por defecto** (configurable con `--points`, mínimo `15500`) con oclusión por profundidad y sombreado direccional 3D.
- **Nieve animada en 3D:** copos con profundidad real, viento suave y parpadeo integrados en el Z-buffer (cruzan por detrás y por delante del árbol).
- **Adornos luminosos y estrella dorada:** 42 esferas 3D con brillo especular y halo aditivo, guirnalda helicoidal centelleante y estrella dorada 3D de doble plano visible en los 360°.
- **Colores ANSI TrueColor de 24 bits** (`\x1b[38;2;R;G;Bm` / `\x1b[48;2;R;G;Bm`) preservando el fondo transparente de terminales modernas (Alacritty, Kitty, Ghostty, WezTerm, Konsole, Foot) y usando *Synchronized Output* (`?2026h`/`?2026l`) sin parpadeos.
- **Tres temas de colores** intercambiables en vivo (`1`, `2`, `3` o `t`):
  1. `classic` — **Clásico / Classic**: pino esmeralda, rubí/oro/zafiro, luces cálidas y estrella dorada.
  2. `frost` / `cachyos` — **Nórdico · CachyOS / Nordic · CachyOS**: pino escarchado turquesa-cian, adornos glaciales y estrella oro champán (detectado automáticamente en CachyOS).
  3. `neon` — **Neón Aurora / Neon Aurora**: follaje índigo-esmeralda bioluminiscente, adornos magenta/cian/ámbar y estrella solar dorada.
- **Dos modos de renderizado nativos** (alternables con `r`):
  - `halfblock` (por defecto): subpíxeles cuadrados `1×2` (`▀`/`▄`/`█`) con color 24-bit independiente por subpíxel.
  - `braille`: ultra-definición `2×4` (`⠀`..`⣿`) con fondo 100% transparente.
- **Modo banner vivo persistente (`--banner`):** sigue animando el árbol 3D mientras escribes y ejecutas comandos justo debajo en tu shell real; acompaña el scroll natural hacia el historial, se detiene automáticamente al salir de pantalla o con `clear`, y se pausa al abrir `vim`/`htop`/`less`.
- **Integración con Fastfetch (`--fastfetch`):** sustituye el logo de Fastfetch por el árbol animado y conserva los módulos y colores de tu configuración.
- **Idioma automático según el usuario:** detecta `LC_ALL`, `LANGUAGE`, `LC_MESSAGES` y `LANG` (español `es`, con fallback automático a inglés `en`). Configurable con `-l` / `--lang <auto|es|en>` o en vivo con `l`.
- **Privacidad por defecto:** la dirección IP está oculta por defecto y solo se consulta/muestra si pasas `--show-ip`.
- **Adaptación en vivo al tamaño de la terminal:** responde a `SIGWINCH`, oculta/reajusta el panel lateral en terminales estrechas y funciona tanto **inline** como en **pantalla completa** (`-f`).

## Compilación e instalación

```bash
git clone https://github.com/KroderDev/xmas-tree.git
cd xmas-tree
cargo build --release

# Instalar para tu usuario
install -Dm755 target/release/xmas-tree ~/.local/bin/xmas-tree

# O instalar globalmente en el sistema
sudo install -Dm755 target/release/xmas-tree /usr/local/bin/xmas-tree
```

## Uso rápido

```bash
# Modo inline por defecto junto a la información del sistema (60 FPS por defecto)
xmas-tree

# Modo banner vivo (sigue animándose a 24 FPS mientras escribes en tu shell)
xmas-tree --banner --fps 24

# Configurar los FPS (1 a 60; p. ej. 24 o 30 FPS en conexiones SSH)
xmas-tree --fps 30
xmas-tree -F 24 --theme frost
xmas-tree --fps=60 --stats

# Mostrar la IP de salida en el panel (oculta por defecto por privacidad)
xmas-tree --show-ip

# Forzar idioma (por defecto sigue el locale del usuario: es, fallback en)
xmas-tree --lang es
xmas-tree -l en

# Tema CachyOS / Nórdico en modo Braille UHD con telemetría
xmas-tree --theme frost --render braille --fps 60 --stats

# Pantalla completa a 60 FPS
xmas-tree --fullscreen --theme neon --fps 60

# Mostrar Fastfetch junto al árbol animado durante 5 segundos
xmas-tree --fastfetch --theme frost --duration 5 --exit-on-key

# Mostrar un archivo MOTD en el panel de xmas-tree
xmas-tree --motd-file /etc/motd --theme classic

# Un solo fotograma estático (ideal para scripts no interactivos /etc/update-motd.d)
xmas-tree --once --theme classic
```

## Integración en CachyOS y servidores Linux

### Banner animado con Fastfetch

`xmas-tree` ejecuta Fastfetch una vez con su logo desactivado: el árbol sigue animándose a la izquierda del panel de Fastfetch mientras usas tu shell debajo. Lee tu configuración habitual de Fastfetch y ajusta la altura del banner para mostrar el panel en el espacio disponible. Si Fastfetch no está instalado o falla, se muestra el panel nativo.

```bash
xmas-tree --banner --fastfetch --theme frost --fps 24
```

Para usar otra configuración, `--fastfetch-config` también activa el panel de Fastfetch:

```bash
xmas-tree --banner --fastfetch-config "$HOME/.config/fastfetch/navidad.jsonc" --fps 24
```

Si ya lanzas Fastfetch al abrir tu shell, reemplaza esa llamada por el bloque de Bash o Fish de abajo y añade `--fastfetch` al comando `xmas-tree` para evitar un saludo duplicado.

### Modo banner vivo al abrir terminal (Bash — `~/.bashrc`)

```bash
if [[ $- == *i* ]] && [ -t 0 ] && [ -t 1 ] \
   && [ "${TERM:-dumb}" != "dumb" ] \
   && [ -z "${XMAS_TREE_DISABLE:-}" ] && [ -z "${XMAS_TREE_BANNER:-}" ] \
   && command -v xmas-tree >/dev/null 2>&1; then
  xmas-tree --banner --fps 24
  _rc=$?
  [ "$_rc" -ne 125 ] && [ "$_rc" -ne 126 ] && [ "$_rc" -ne 127 ] && exit "$_rc"
fi
```

### Fish (`~/.config/fish/config.fish` — shell por defecto en CachyOS)

```fish
if status is-interactive; and isatty stdin; and isatty stdout
    if test -z "$XMAS_TREE_DISABLE" -a -z "$XMAS_TREE_BANNER"; and command -q xmas-tree
        xmas-tree --banner --theme frost --fps 24
        set -l rc $status
        if test $rc -ne 125 -a $rc -ne 126 -a $rc -ne 127
            exit $rc
        end
    end
end
```

### Servidor SSH (`/etc/profile.d/99-xmas-tree.sh`)

```sh
case "$-" in
  *i*)
    if [ -t 0 ] && [ -t 1 ] \
       && [ "${TERM:-dumb}" != "dumb" ] \
       && [ -z "${XMAS_TREE_DISABLE:-}" ] && [ -z "${XMAS_TREE_BANNER:-}" ] \
       && command -v xmas-tree >/dev/null 2>&1; then
      xmas-tree --banner --login-shell --fps 24
      _rc=$?
      [ "$_rc" -ne 125 ] && [ "$_rc" -ne 126 ] && [ "$_rc" -ne 127 ] && exit "$_rc"
    fi
    ;;
esac
```

### Saludo temporal inline (sin wrapper PTY)

```bash
# Anima 4 segundos o hasta pulsar cualquier tecla, dejando el saludo final limpio arriba del prompt
xmas-tree --theme frost --duration 4 --exit-on-key
```

## Controles interactivos (modo inline / pantalla completa)

| Tecla | Acción |
| --- | --- |
| `1` / `2` / `3` | Seleccionar tema (Clásico / Nórdico CachyOS / Neón Aurora) |
| `t` | Ciclar tema de colores |
| `r` | Alternar renderizado (`HalfBlock 24-bit` ↔ `Braille UHD`) |
| `s` | Activar / desactivar nieve animada |
| `w` | Mostrar / ocultar panel de bienvenida |
| `l` | Cambiar idioma en vivo (`ES` ↔ `EN`) |
| `p` o `Espacio` | Pausar / reanudar rotación |
| `+` / `-` | Aumentar / reducir velocidad de rotación |
| `[` / `]` | Reducir / aumentar FPS objetivo en vivo (`1..60`) |
| `i` | Mostrar / ocultar telemetría en vivo (FPS reales/objetivo, puntos, latencia) |
| `q` / `Esc` / `Ctrl+C` | Salir limpiamente |

## Licencia

[MIT](LICENSE)
