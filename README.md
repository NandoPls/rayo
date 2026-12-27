<p align="center"><img src="assets/rayo-256.png" width="96" alt="rayo"></p>

# rayo (Linux)

Terminal para Linux en Rust, para uso personal. Objetivo: lo más ligera y rápida
posible, con extras pensados para usar Claude Code. Es la versión para Linux de
[rayo para Windows](https://github.com/NandoPls/rayo/tree/master): solo **Wayland** (hecha y
probada en CachyOS con GNOME).

Sin cuentas ni telemetría. Lo único que usa la red es el autoupdate (`git fetch`),
y se puede apagar. Un solo binario de ~2 MB.

> **Beta.** Uso diario personal; puede tener bordes.

## Instalar

Requiere Rust ([rustup](https://rustup.rs)) y un compilador de C (`base-devel`).

```
git clone -b linux https://github.com/NandoPls/rayo rayo-linux
cd rayo-linux
./install.sh
```

Compila, copia el binario a `~/.local/bin/rayo` y agrega, sin `sudo`:

- **rayo** en el menú de aplicaciones.
- **Abrir en rayo** en Archivos (Nautilus): click derecho > Scripts.

`--claude-hooks` agrega el estado de Claude Code en las pestañas,
`--no-autoupdate` compila sin autoupdate y `--uninstall` quita todo.

`rayo <carpeta>` abre la primera pestaña en esa carpeta.

## Atajos

| Tecla | Acción |
|---|---|
| Ctrl+C | Copia si hay selección; si no, manda ^C |
| Ctrl+V / Ctrl+Shift+V | Pega (bracketed paste si la app lo pide) |
| Ctrl+Shift+C | Copia |
| Click derecho | Copia si hay selección; si no, pega |
| Click del medio | Pega |
| Doble / triple click | Selecciona palabra / línea |
| Shift + arrastrar | Selecciona aunque la app use el mouse |
| **Ctrl + click** | Abre la URL o la ruta `archivo:línea` bajo el mouse |
| **Ctrl+Shift+F** | Buscar en el historial (Enter: anterior, Shift+Enter: siguiente, Esc: cerrar) |
| Shift+PageUp / PageDown | Scroll del historial |
| Ctrl+= / Ctrl+- / Ctrl+0 | Fuente más grande / más chica / original |
| Ctrl+Shift+T / Ctrl+Shift+D / click en `+` | Pestaña nueva, en la misma carpeta que la actual |
| Ctrl+W / Ctrl+Shift+W / click medio en la pestaña | Cerrar pestaña |
| Ctrl+Tab / Ctrl+Shift+Tab | Pestaña siguiente / anterior |
| Ctrl o Alt + 1…8 / Ctrl o Alt + 9 | Ir a la pestaña N / a la última |
| Arrastrar pestaña | Reordenar |
| Doble click en la barra | Maximizar / restaurar |
| Ctrl+Shift+N | Ventana nueva |

## Extras para Claude Code

- **Ctrl+click en rutas**: `src/main.rs:120:5`, `Update(src/x.rs)`, `archivo.ts(33,7)`
  y similares abren el archivo en esa línea (VS Code si está instalado, o el
  editor de `editor` en la config). Con Ctrl apretado, las rutas que existen se
  subrayan. Las rutas relativas se resuelven en la carpeta real del proceso que
  corre en la pestaña (Claude Code, el shell...), leída de `/proc`: no hace
  falta configurar el prompt. Imágenes, PDFs y carpetas se abren con la app
  predeterminada. Rutas y URLs partidas en varias filas (por el ancho de la ventana o
  porque Claude las corta en el borde) se detectan enteras.
- **Ctrl+Z deshace en Claude Code**: si la pestaña tiene `claude` corriendo,
  Ctrl+Z manda Ctrl+_ (el deshacer de Claude). En el resto, Ctrl+Z normal.
- **Shift+Enter = salto de línea** en el prompt de Claude (manda `ESC CR`), sin `/terminal-setup`.
- **Aviso del escritorio**: si llega un BEL con la ventana sin foco, rayo pide atención.
  Útil cuando Claude termina o pide permiso. Para eso, en Claude Code poner las
  notificaciones en *terminal bell* (`/config`).
- **Pegar imágenes**: Ctrl+V con una imagen en el portapapeles le manda Ctrl+V a
  Claude Code, que la lee solo (necesita `wl-clipboard`). Archivos copiados en
  Archivos se pegan como rutas.
- **Arrastrar archivos** a la ventana pega su ruta (Claude Code abre imágenes así).
- **Punto naranja en la pestaña** cuando una sesión en segundo plano hace sonar la
  campana (Claude terminó o pide permiso).
- **Estado de Claude en la pestaña** (con los hooks de abajo): anillo = trabajando,
  punto amarillo = pide permiso, punto verde = terminó y no lo viste. Los hooks
  corren `rayo --hook <estado>`, que avisa a la ventana por un socket local en
  `$XDG_RUNTIME_DIR`; fuera de rayo no hacen nada. `./install.sh --claude-hooks`
  los agrega a `~/.claude/settings.json` (con respaldo) y `--uninstall` los quita.
- **Emojis a color** (Noto Color Emoji).
- **Cajas y bloques dibujados a mano**: `╭─╮│╰╯`, `▐▛███▜▌`, braille de spinners y
  separadores powerline encajan pixel-perfect, sin huecos entre líneas.
- **Itálica** (sintética, sin cargar otra fuente): el texto que Claude pone en
  cursiva se ve en cursiva.
- Variable `TERM_PROGRAM=rayo` para que scripts detecten la terminal.

Los plugins, skills, hooks y servidores MCP de Claude Code viven dentro de Claude
Code, no en la terminal: funcionan en rayo igual que en cualquier otra.

## Config

Opcional. `~/.config/rayo/rayo.conf` (o la ruta en `RAYO_CONFIG`).
Ver [`rayo.conf.example`](rayo.conf.example).

## Cómo funciona

- `alacritty_terminal`: parser VT, grilla, scrollback, selección y PTY.
- `winit` (ventana e input) + `softbuffer` (memoria compartida de Wayland). Sin GPU.
- El portapapeles y arrastrar archivos hablan Wayland directo (`src/wayland.rs`),
  sobre la misma conexión de la ventana.
- **Autoupdate desde git**: `install.sh` graba en el binario la carpeta del repo y
  el commit compilado. Al abrir (como mucho cada 6 h) rayo hace `git fetch`; si hay
  commits nuevos corre `install.sh --update` con prioridad baja: `git pull --ff-only`
  solo si no hay cambios locales, compila e instala. Se usa al reabrir rayo y un
  punto verde en el botón de ajustes avisa. Se apaga en ajustes → "Actualizar
  solo". Salida del último intento en `~/.config/rayo/update.log`.
- Si rayo se cae por un error, lo anota en `~/.config/rayo/crash.log` y lo avisa.
- Sin marco del sistema: barra propia con pestañas y botones, dibujada en el mismo
  framebuffer.
- Cada pestaña es una `Term` + PTY con su propio hilo; las de fondo no dibujan.
- Solo se redibujan las filas que cambiaron (damage tracking) y solo esas se presentan.
- Máximo un frame por refresco del monitor; una tecla suelta se pinta al instante.
- Fuentes con `ab_glyph` sobre archivos mapeados en memoria: las de respaldo
  (símbolos, emoji, CJK) solo se abren cuando aparece un carácter que la principal no tiene.
- Negrita real (eje `wght` o el archivo `-Bold` de la fuente); itálica inclinando
  el glifo ya rasterizado.
- Búsqueda literal propia (smart case) en vez del motor regex de `alacritty_terminal`,
  que sumaba ~0.7 MB al exe.
- El ícono se regenera con `python assets/icon.py` (necesita Pillow).

## Diferencias con la versión de Windows

- Sin botón de dictado (usaba el de Windows).
- Esquinas rectas y sin sombra.

## Licencia

MIT. Ver [`LICENSE`](LICENSE).
