# rayo

Terminal para Windows en Rust, para uso personal. Objetivo: lo más ligera y rápida
posible, con extras pensados para usar Claude Code.

Sin cuentas, sin telemetría, sin red. Un solo `.exe`.

## Números (medidos en esta máquina)

| | rayo |
|---|---|
| Binario release | ~0.9 MB |
| RAM en reposo | ~14 MB privados |
| RAM con 10k líneas de scrollback llenas | ~41 MB |
| Ventana visible desde el lanzamiento | ~60–70 ms (en frío ~220 ms) |

Volcar 100k líneas (~8 MB) con `cmd /c type`:

| Terminal | Tiempo |
|---|---|
| rayo | 3.46–3.79 s |
| conhost (consola clásica) | 3.56 s |
| Windows Terminal 1.25 | 3.15–3.38 s |

El límite en volumen es ConPTY (la capa de consola de Windows que usan todas).
Windows Terminal trae un ConPTY más nuevo; rayo usa el del sistema.

## Compilar

```
cargo build --release
target\release\rayo.exe
```

## Atajos

| Tecla | Acción |
|---|---|
| Ctrl+C | Copia si hay selección; si no, manda ^C |
| Ctrl+V / Ctrl+Shift+V | Pega (bracketed paste si la app lo pide) |
| Ctrl+Shift+C | Copia |
| Click derecho | Copia si hay selección; si no, pega |
| Doble / triple click | Selecciona palabra / línea |
| Shift + arrastrar | Selecciona aunque la app use el mouse |
| Shift+PageUp / PageDown | Scroll del historial |
| Ctrl+= / Ctrl+- / Ctrl+0 | Fuente más grande / más chica / original |
| Ctrl+Shift+T / click en `+` | Pestaña nueva |
| Ctrl+Shift+W / click medio en la pestaña | Cerrar pestaña |
| Ctrl+Tab / Ctrl+Shift+Tab | Pestaña siguiente / anterior |
| Ctrl+1…8 / Ctrl+9 | Ir a la pestaña N / a la última |
| Arrastrar pestaña | Reordenar |
| Doble click en la barra | Maximizar / restaurar |
| Ctrl+Shift+N | Ventana nueva |

## Extras para Claude Code

- **Shift+Enter = salto de línea** en el prompt de Claude (manda `ESC CR`), sin `/terminal-setup`.
- **Aviso en la barra de tareas**: si llega un BEL con la ventana sin foco, el ícono parpadea.
  Útil cuando Claude termina o pide permiso. Para eso, en Claude Code poner las
  notificaciones en *terminal bell* (`/config`).
- **Pegar imágenes**: Ctrl+V con una imagen en el portapapeles (Lightshot, Recortes,
  navegador) manda Alt+V, que es la tecla con la que Claude Code en Windows lee la imagen.
  Archivos copiados en el Explorador se pegan como rutas.
- **Arrastrar archivos** a la ventana pega su ruta (Claude Code abre imágenes así).
- **Punto naranja en la pestaña** cuando una sesión en segundo plano hace sonar la
  campana (Claude terminó o pide permiso).
- **Cajas y bloques dibujados a mano**: `╭─╮│╰╯`, `▐▛███▜▌`, braille de spinners y
  separadores powerline encajan pixel-perfect, sin huecos entre líneas.
- Variable `TERM_PROGRAM=rayo` para que scripts detecten la terminal.

## Config

Opcional. `%APPDATA%\rayo\rayo.conf` (o la ruta en `RAYO_CONFIG`).
Ver [`rayo.conf.example`](rayo.conf.example).

## Cómo funciona

- `alacritty_terminal`: parser VT, grilla, scrollback, selección, ConPTY.
- Sin marco de Windows: barra propia con pestañas y botones dibujada en el mismo
  framebuffer. Esquinas redondeadas y borde vía DWM en Windows 11.
- Cada pestaña es una `Term` + ConPTY con su propio hilo; las de fondo no dibujan.
- `winit` (ventana e input) + `softbuffer` (framebuffer por CPU, presentado con GDI).
  Sin GPU: arranque instantáneo y sin cola de frames de swapchain.
- Solo se redibujan las filas que cambiaron (damage tracking) y solo esas se presentan.
- Máximo un frame por refresco del monitor; una tecla suelta se pinta al instante.
- Fuentes con `ab_glyph` sobre archivos mapeados en memoria: las de respaldo
  (símbolos, emoji, CJK) solo se abren cuando aparece un carácter que la principal no tiene.
- Negrita real vía eje `wght` de Cascadia Mono (fuente variable).

## Pendiente

- Estado detallado de cada sesión de Claude (trabajando / esperando / libre) vía hooks.
- Rutas `archivo:línea` clicables.
- ConPTY nuevo (`conpty.dll` + `OpenConsole.exe`) junto al exe.
- Itálica, búsqueda en el historial.

## Licencia

MIT. Ver [`LICENSE`](LICENSE).
