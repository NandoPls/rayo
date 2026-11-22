<p align="center"><img src="assets/rayo-256.png" width="96" alt="rayo"></p>

# rayo

Terminal para Windows en Rust, para uso personal. Objetivo: lo más ligera y rápida
posible, con extras pensados para usar Claude Code.

Sin cuentas, sin telemetría, sin red: rayo no abre ninguna conexión ni guarda
nada fuera de su archivo de config. Un solo `.exe` de ~1 MB.

> **Beta.** Uso diario personal; puede tener bordes.

## Instalar

Requiere Rust (`rustup`, toolchain MSVC).

```
git clone https://github.com/NandoPls/rayo
cd rayo
.\install.ps1
```

Compila, copia el exe a `%LOCALAPPDATA%\Programs\rayo` y agrega:

- **rayo** en el menú Inicio (buscarlo escribiendo "rayo") y en Win+R.
- **Abrir en rayo** al hacer click derecho en una carpeta o en el fondo de una
  (en Windows 11, dentro de "Mostrar más opciones").

Sin admin. `.\install.ps1 -NoContextMenu` lo instala sin el menú contextual;
`.\install.ps1 -Uninstall` quita todo. Para anclarlo a la barra de tareas:
click derecho en el ícono > Anclar.

El exe se compila sin rutas de la máquina adentro (`--remap-path-prefix`), así
no lleva el nombre de usuario.

`rayo.exe <carpeta>` abre la primera pestaña en esa carpeta.

## Números (medidos en esta máquina)

| | rayo |
|---|---|
| Binario release | ~1.0 MB |
| RAM en reposo | ~14 MB privados |
| RAM con 10k líneas de scrollback llenas | ~41 MB |
| Ventana visible desde el lanzamiento | ~55–110 ms |

Volcar 100k líneas (~8 MB) con `cmd /c type`:

| Terminal | Tiempo |
|---|---|
| rayo | 3.46–3.79 s |
| conhost (consola clásica) | 3.56 s |
| Windows Terminal 1.25 | 3.15–3.38 s |

El límite en volumen es ConPTY (la capa de consola de Windows que usan todas).
Windows Terminal trae un ConPTY más nuevo; rayo usa el del sistema.

## Atajos

| Tecla | Acción |
|---|---|
| Ctrl+C | Copia si hay selección; si no, manda ^C |
| Ctrl+V / Ctrl+Shift+V | Pega (bracketed paste si la app lo pide) |
| Ctrl+Shift+C | Copia |
| Click derecho | Copia si hay selección; si no, pega |
| Doble / triple click | Selecciona palabra / línea |
| Shift + arrastrar | Selecciona aunque la app use el mouse |
| **Ctrl + click** | Abre la URL o la ruta `archivo:línea` bajo el mouse |
| **Ctrl+Shift+F** | Buscar en el historial (Enter: anterior, Shift+Enter: siguiente, Esc: cerrar) |
| Shift+PageUp / PageDown | Scroll del historial |
| Ctrl+= / Ctrl+- / Ctrl+0 | Fuente más grande / más chica / original |
| Ctrl+Shift+T / Ctrl+Shift+D / click en `+` | Pestaña nueva, en la misma carpeta que la actual |
| Ctrl+W / Ctrl+Shift+W / click medio en la pestaña | Cerrar pestaña |
| Ctrl+Tab / Ctrl+Shift+Tab | Pestaña siguiente / anterior |
| Ctrl+1…8 / Ctrl+9 | Ir a la pestaña N / a la última |
| Arrastrar pestaña | Reordenar |
| Doble click en la barra | Maximizar / restaurar |
| Ctrl+Shift+N | Ventana nueva |

## Extras para Claude Code

- **Ctrl+click en rutas**: `src/main.rs:120:5`, `Update(src/x.rs)`, `archivo.rs(33,7)`
  (MSVC) y similares abren el archivo en esa línea (VS Code si está instalado, o el
  editor de `editor` en la config). Con Ctrl apretado, las rutas que existen se
  subrayan. Las rutas relativas se resuelven en la carpeta real del proceso que
  corre en la pestaña (Claude Code, el shell...), leída del propio proceso: no hace
  falta configurar el prompt. Imágenes, PDFs y carpetas se abren con la app de
  Windows. Rutas y URLs partidas en varias filas (por el ancho de la ventana o
  porque Claude las corta en el borde) se detectan enteras.
- **Ctrl+Z deshace en Claude Code**: si la pestaña tiene `claude.exe` corriendo,
  Ctrl+Z manda Ctrl+_ (el deshacer de Claude). En el resto, Ctrl+Z normal.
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
- **Estado de Claude en la pestaña** (con los hooks de abajo): anillo = trabajando,
  punto amarillo = pide permiso, punto verde = terminó y no lo viste. Los hooks
  corren `rayo.exe --hook <estado>`, que avisa a la ventana por un named pipe local
  (rechaza clientes remotos); fuera de rayo no hacen nada. `install.ps1` los agrega
  solo a `~/.claude/settings.json` (con respaldo; `-NoClaudeHooks` para no tocarlo,
  `-Uninstall` los quita). Quedan así:

  ```json
  "hooks": {
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "C:/Users/TU_USUARIO/AppData/Local/Programs/rayo/rayo.exe --hook working" }] }],
    "PostToolUse": [{ "matcher": "*", "hooks": [{ "type": "command", "command": ".../rayo.exe --hook working" }] }],
    "Notification": [{ "matcher": "permission_prompt|elicitation_dialog", "hooks": [{ "type": "command", "command": ".../rayo.exe --hook wait" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": ".../rayo.exe --hook done" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": ".../rayo.exe --hook off" }] }]
  }
  ```
- **Cajas y bloques dibujados a mano**: `╭─╮│╰╯`, `▐▛███▜▌`, braille de spinners y
  separadores powerline encajan pixel-perfect, sin huecos entre líneas.
- **Itálica** (sintética, sin cargar otra fuente): el texto que Claude pone en
  cursiva se ve en cursiva.
- Variable `TERM_PROGRAM=rayo` para que scripts detecten la terminal.

Los plugins, skills, hooks y servidores MCP de Claude Code viven dentro de Claude
Code, no en la terminal: funcionan en rayo igual que en cualquier otra.

## Config

Opcional. `%APPDATA%\rayo\rayo.conf` (o la ruta en `RAYO_CONFIG`).
Ver [`rayo.conf.example`](rayo.conf.example).

## Cómo funciona

- `alacritty_terminal`: parser VT, grilla, scrollback, selección, ConPTY.
- `install.ps1` pone junto al exe `conpty.dll` + `OpenConsole.exe` del paquete NuGet
  oficial de Microsoft (verifica la firma): ~10–25% más rápido con salida grande que
  el ConPTY de Windows. `-NoConpty` para no usarlos.
- **Autoupdate desde git**: `install.ps1` graba en el exe la carpeta del repo y el
  commit compilado. Al abrir (como mucho cada 6 h) rayo hace `git fetch`; si hay
  commits nuevos, locales o del remoto, corre `install.ps1 -Update` escondido y con
  prioridad baja: `git pull --ff-only` solo si el árbol está limpio, compila e
  instala. La versión nueva se usa al reabrir rayo (nunca cierra pestañas) y un
  punto verde en el botón de ajustes avisa. Se apaga en ajustes → "Actualizar
  solo". Salida del último intento en `%APPDATA%\rayo\update.log`. Para publicar
  un exe sin rutas de esta máquina: `install.ps1 -NoAutoUpdate`.
- Si rayo se cae por un error, lo anota en `%APPDATA%\rayo\crash.log` y lo avisa.
- Sin marco de Windows: barra propia con pestañas y botones dibujada en el mismo
  framebuffer. Esquinas redondeadas y borde vía DWM en Windows 11.
- Cada pestaña es una `Term` + ConPTY con su propio hilo; las de fondo no dibujan.
- `winit` (ventana e input) + `softbuffer` (framebuffer por CPU, presentado con GDI).
  Sin GPU: arranque instantáneo y sin cola de frames de swapchain.
- Solo se redibujan las filas que cambiaron (damage tracking) y solo esas se presentan.
- Máximo un frame por refresco del monitor; una tecla suelta se pinta al instante.
- Fuentes con `ab_glyph` sobre archivos mapeados en memoria: las de respaldo
  (símbolos, emoji, CJK) solo se abren cuando aparece un carácter que la principal no tiene.
- Negrita real vía eje `wght` de Cascadia Mono (fuente variable); itálica inclinando
  el glifo ya rasterizado.
- Búsqueda literal propia (smart case) en vez del motor regex de `alacritty_terminal`,
  que sumaba ~0.7 MB al exe.
- Ícono y datos de versión embebidos con `embed-resource` (`assets/`; el ícono se
  regenera con `python assets/icon.py`).

## Pendiente

- Nada urgente.

## Licencia

MIT. Ver [`LICENSE`](LICENSE).
