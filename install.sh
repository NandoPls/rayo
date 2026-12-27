#!/usr/bin/env bash
# Instala rayo para el usuario actual (sin sudo):
#   ~/.local/bin/rayo, acceso en el menu de apps e icono, y "Abrir en rayo" en
#   el menu Scripts de Archivos (Nautilus).
#
#   ./install.sh                  compilar e instalar / actualizar
#   ./install.sh --claude-hooks   ademas, estado de Claude Code en las pestañas
#                                 (edita ~/.claude/settings.json, con respaldo)
#   ./install.sh --no-autoupdate  binario sin autoupdate ni rutas de esta maquina
#   ./install.sh --update         lo que usa el autoupdate: git pull (si no hay
#                                 cambios locales) + compilar + instalar
#   ./install.sh --uninstall      quitar todo (se conserva ~/.config/rayo)
set -euo pipefail

src=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
bin=$HOME/.local/bin/rayo
data=${XDG_DATA_HOME:-$HOME/.local/share}
desktop=$data/applications/rayo.desktop
icon=$data/icons/hicolor/256x256/apps/rayo.png
script="$data/nautilus/scripts/Abrir en rayo"

hooks=0 auto=1 update=0 uninstall=0
for a in "$@"; do
  case $a in
    --claude-hooks) hooks=1 ;;
    --no-autoupdate) auto=0 ;;
    --update) update=1 ;;
    --uninstall) uninstall=1 ;;
    *) echo "Opcion desconocida: $a" >&2; exit 2 ;;
  esac
done

# Agrega (add) o quita (remove) los hooks de rayo en la config de Claude Code.
claude_hooks() {
  RAYO_BIN=$bin python3 - "$1" <<'PY'
import json, os, shutil, sys
from pathlib import Path
add = sys.argv[1] == "add"
file = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude") / "settings.json"
if not file.parent.is_dir():
    sys.exit()
cfg = json.loads(file.read_text()) if file.exists() else {}
hooks = cfg.get("hooks", {})
before = json.dumps(cfg)
mine = lambda e: any("rayo --hook" in h.get("command", "") for h in e.get("hooks", []))
for event, state, matcher in [
    ("UserPromptSubmit", "working", None),
    ("PostToolUse", "working", "*"),
    ("Notification", "wait", "permission_prompt|elicitation_dialog"),
    ("Stop", "done", None),
    ("SessionEnd", "off", None),
]:
    keep = [e for e in hooks.get(event, []) if not mine(e)]
    if add:
        entry = {"matcher": matcher} if matcher else {}
        entry["hooks"] = [{"type": "command", "command": f"{os.environ['RAYO_BIN']} --hook {state}", "timeout": 5}]
        keep.append(entry)
    if keep:
        hooks[event] = keep
    else:
        hooks.pop(event, None)
if hooks:
    cfg["hooks"] = hooks
else:
    cfg.pop("hooks", None)
if json.dumps(cfg) == before:
    sys.exit()
if file.exists():
    shutil.copy2(file, f"{file}.bak-rayo")
file.write_text(json.dumps(cfg, indent=2, ensure_ascii=False) + "\n")
print("Hooks de Claude Code", "agregados" if add else "quitados")
PY
}

if ((uninstall)); then
  claude_hooks remove
  rm -f -- "$bin" "$desktop" "$icon" "$script"
  echo "rayo desinstalado. La config en ~/.config/rayo se conserva."
  exit
fi

if ((update)); then
  # Solo sin cambios locales y sin divergir: nunca pisar trabajo.
  if [[ -z $(git -C "$src" status --porcelain --untracked-files=no) ]]; then
    git -C "$src" pull --ff-only --quiet || true
  fi
fi

PATH=$PATH:${CARGO_HOME:-$HOME/.cargo}/bin
command -v cargo >/dev/null || { echo "Falta Rust: https://rustup.rs" >&2; exit 1; }
# Los mensajes de panic llevan rutas con el nombre de usuario: se neutralizan.
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~${sep}--remap-path-prefix=$src=rayo"
if ((auto)) && commit=$(git -C "$src" rev-parse HEAD 2>/dev/null); then
  export RAYO_SRC=$src RAYO_COMMIT=$commit
fi
cargo build --release --locked --manifest-path "$src/Cargo.toml" --target-dir "$src/target/dist"

# install reemplaza el archivo: las ventanas abiertas siguen con el anterior.
install -Dm755 "$src/target/dist/release/rayo" "$bin"
install -Dm644 "$src/assets/rayo-256.png" "$icon"
mkdir -p "$(dirname "$desktop")" "$(dirname "$script")"
cat >"$desktop" <<EOF
[Desktop Entry]
Type=Application
Name=rayo
GenericName=Terminal
Comment=Terminal ligera y rápida
Exec="$bin" %f
Icon=rayo
Terminal=false
Categories=System;TerminalEmulator;
Keywords=terminal;consola;shell;claude;
StartupWMClass=rayo
StartupNotify=true
Actions=new;

[Desktop Action new]
Name=Ventana nueva
Exec="$bin" --new
EOF
cat >"$script" <<EOF
#!/bin/sh
# Nautilus corre los scripts dentro de la carpeta que se esta viendo.
d=\$(printf '%s' "\$NAUTILUS_SCRIPT_SELECTED_FILE_PATHS" | head -n 1)
[ -d "\$d" ] || d=\$PWD
exec "$bin" "\$d"
EOF
chmod +x "$script"
update-desktop-database "$data/applications" 2>/dev/null || true
gtk-update-icon-cache -qtf "$data/icons/hicolor" 2>/dev/null || true
if ((hooks)); then claude_hooks add; fi
echo "rayo instalado: $bin ($(($(stat -c %s "$bin") / 1024)) KB)"
