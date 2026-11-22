<#
Instala rayo para el usuario actual (sin admin):
  - compila en release sin rutas de esta maquina dentro del exe
  - copia a %LOCALAPPDATA%\Programs\rayo\rayo.exe
  - acceso en el menu Inicio (buscar "rayo") y Win+R -> rayo
  - "Abrir en rayo" en el menu contextual de carpetas (Mostrar mas opciones en Windows 11)

  .\install.ps1                 compilar e instalar / actualizar
  .\install.ps1 -NoContextMenu  sin menu contextual
  .\install.ps1 -Uninstall      quitar todo (la config en %APPDATA%\rayo se conserva)
#>
param([switch]$Uninstall, [switch]$NoBuild, [switch]$NoContextMenu)
$ErrorActionPreference = 'Stop'
if (-not $env:LOCALAPPDATA -or -not $env:APPDATA) { throw 'LOCALAPPDATA/APPDATA no definidos' }

$dir = Join-Path $env:LOCALAPPDATA 'Programs\rayo'
$exe = Join-Path $dir 'rayo.exe'
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'rayo.lnk'
$appPaths = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\rayo.exe'
$menus = @(
  @{ Key = 'HKCU:\Software\Classes\Directory\Background\shell\rayo'; Arg = '%V' },
  @{ Key = 'HKCU:\Software\Classes\Directory\shell\rayo'; Arg = '%1' }
)

function Remove-Menus { foreach ($m in $menus) { if (Test-Path $m.Key) { Remove-Item $m.Key -Recurse -Force } } }

if ($Uninstall) {
  if (Test-Path $lnk) { Remove-Item $lnk -Force }
  if (Test-Path $appPaths) { Remove-Item $appPaths -Recurse -Force }
  Remove-Menus
  if (Test-Path $exe) { Remove-Item $exe -Force }
  if (Test-Path "$exe.old") { Remove-Item "$exe.old" -Force -ErrorAction SilentlyContinue }
  if ((Test-Path $dir) -and -not (Get-ChildItem $dir)) { Remove-Item $dir -Force }
  'rayo desinstalado. La config en %APPDATA%\rayo se conserva.'
  return
}

$src = Join-Path $PSScriptRoot 'target\dist\release\rayo.exe'
if (-not $NoBuild) {
  $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
  $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
  # Los mensajes de panic de las dependencias llevan la ruta del registro de cargo
  # (con el nombre de usuario). Se reemplazan por rutas neutras.
  $flags = @(
    "--remap-path-prefix=$cargoHome=~/.cargo",
    "--remap-path-prefix=$rustupHome=~/.rustup",
    "--remap-path-prefix=$PSScriptRoot=rayo"
  )
  $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
  # cargo escribe el progreso en stderr; Windows PowerShell lo toma como error si se redirige.
  $ErrorActionPreference = 'Continue'
  try {
    # target-dir aparte: no invalida los builds normales de desarrollo.
    cargo build --release --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml') --target-dir (Join-Path $PSScriptRoot 'target\dist')
    if ($LASTEXITCODE) { throw 'cargo build fallo' }
  } finally {
    Remove-Item Env:CARGO_ENCODED_RUSTFLAGS
    $ErrorActionPreference = 'Stop'
  }
}
if (-not (Test-Path $src)) { throw "No existe $src (compilar primero)" }

New-Item -ItemType Directory -Force $dir | Out-Null
# Copias viejas que ya no esten en uso.
Get-ChildItem $dir -Filter 'rayo*.old' | Remove-Item -Force -ErrorAction SilentlyContinue
if (Test-Path $exe) {
  # Si rayo esta abierto el exe esta bloqueado, pero Windows deja renombrarlo.
  # Nombre unico: una copia .old anterior puede seguir abierta en otra ventana.
  Rename-Item $exe "rayo.$([DateTime]::Now.Ticks).old" -Force
}
Copy-Item $src $exe
Get-ChildItem $dir -Filter 'rayo*.old' | Remove-Item -Force -ErrorAction SilentlyContinue

$ws = New-Object -ComObject WScript.Shell
$s = $ws.CreateShortcut($lnk)
$s.TargetPath = $exe
$s.WorkingDirectory = $env:USERPROFILE
$s.IconLocation = "$exe,0"
$s.Description = 'Terminal ligera y rapida'
$s.Save()

New-Item $appPaths -Force | Out-Null
Set-ItemProperty $appPaths '(default)' $exe
Set-ItemProperty $appPaths 'Path' $dir

if ($NoContextMenu) {
  Remove-Menus
} else {
  foreach ($m in $menus) {
    New-Item "$($m.Key)\command" -Force | Out-Null
    Set-ItemProperty $m.Key '(default)' 'Abrir en rayo'
    Set-ItemProperty $m.Key 'Icon' "`"$exe`",0"
    Set-ItemProperty "$($m.Key)\command" '(default)' "`"$exe`" `"$($m.Arg)`""
  }
}

$kb = [math]::Round((Get-Item $exe).Length / 1KB)
"rayo instalado: $exe ($kb KB)"
'Buscalo como "rayo" en Inicio o con Win+R. Para anclarlo: click derecho > Anclar a la barra de tareas.'
