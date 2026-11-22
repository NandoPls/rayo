<#
Instala rayo para el usuario actual (sin admin):
  - compila en release sin rutas de esta maquina dentro del exe
  - copia a %LOCALAPPDATA%\Programs\rayo\rayo.exe
  - acceso en el menu Inicio (buscar "rayo") y Win+R -> rayo
  - "Abrir en rayo" en el menu contextual de carpetas (Mostrar mas opciones en Windows 11)
  - conpty.dll + OpenConsole.exe nuevos de Microsoft (NuGet, firma verificada):
    la salida grande va ~10-25% mas rapido que con el ConPTY de Windows
  - hooks de Claude Code en ~/.claude/settings.json (estado en las pestanas),
    con respaldo previo; solo agrega los que falten
  - autoupdate: el exe guarda esta carpeta y el commit; rayo mira el repo cada
    6 h y si hay commits nuevos corre este script con -Update

  .\install.ps1                 compilar e instalar / actualizar
  .\install.ps1 -NoContextMenu  sin menu contextual
  .\install.ps1 -NoConpty       usar el ConPTY de Windows (quita conpty.dll si estaba)
  .\install.ps1 -NoClaudeHooks  no tocar la config de Claude Code
  .\install.ps1 -NoAutoUpdate   exe sin autoupdate ni rutas de esta maquina (para publicar)
  .\install.ps1 -Update         lo que usa el autoupdate: git pull (si el arbol esta
                                limpio) + compilar + instalar, con las opciones de antes
  .\install.ps1 -Uninstall      quitar todo (la config en %APPDATA%\rayo se conserva)
#>
param([switch]$Uninstall, [switch]$NoBuild, [switch]$NoContextMenu, [switch]$NoConpty,
  [switch]$NoClaudeHooks, [switch]$NoAutoUpdate, [switch]$Update)
$ErrorActionPreference = 'Stop'
if (-not $env:LOCALAPPDATA -or -not $env:APPDATA) { throw 'LOCALAPPDATA/APPDATA no definidos' }

$dir = Join-Path $env:LOCALAPPDATA 'Programs\rayo'
$exe = Join-Path $dir 'rayo.exe'
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'rayo.lnk'
$conptyVer = '1.25.261109001'
$conptyFiles = @('conpty.dll', 'OpenConsole.exe')
$appPaths = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\rayo.exe'
$menus = @(
  @{ Key = 'HKCU:\Software\Classes\Directory\Background\shell\rayo'; Arg = '%V' },
  @{ Key = 'HKCU:\Software\Classes\Directory\shell\rayo'; Arg = '%1' }
)

function Remove-Menus { foreach ($m in $menus) { if (Test-Path $m.Key) { Remove-Item $m.Key -Recurse -Force } } }

# Hooks de Claude Code -> `rayo.exe --hook <estado>`. $add = agregar los que
# falten; si no, quitar los de rayo. Respaldo antes de escribir.
$claudeHooks = @(
  @{ Event = 'UserPromptSubmit'; State = 'working' },
  @{ Event = 'PostToolUse'; State = 'working'; Matcher = '*' },
  @{ Event = 'Notification'; State = 'wait'; Matcher = 'permission_prompt|elicitation_dialog' },
  @{ Event = 'Stop'; State = 'done' },
  @{ Event = 'SessionEnd'; State = 'off' }
)
function Set-ClaudeHooks([bool]$add) {
  $cdir = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $env:USERPROFILE '.claude' }
  if (-not (Test-Path $cdir)) { return }
  $file = Join-Path $cdir 'settings.json'
  $raw = if (Test-Path $file) { [IO.File]::ReadAllText($file) } else { '{}' }
  $cfg = $raw | ConvertFrom-Json
  if (-not $cfg) { $cfg = New-Object PSObject }
  $isRayo = { param($e) @($e.hooks | Where-Object { $_.command -match 'rayo\.exe --hook' }).Count -gt 0 }
  $hooks = $cfg.hooks
  $changed = $false
  if ($add) {
    if (-not $hooks) { $hooks = New-Object PSObject; $cfg | Add-Member -NotePropertyName hooks -NotePropertyValue $hooks }
    $cmd = $exe.Replace([char]92, [char]47) + ' --hook '
    foreach ($h in $claudeHooks) {
      $list = @($hooks.($h.Event) | Where-Object { $_ })
      if (@($list | Where-Object { & $isRayo $_ }).Count) { continue }
      $entry = [ordered]@{}
      if ($h.Matcher) { $entry.matcher = $h.Matcher }
      $entry.hooks = @([ordered]@{ type = 'command'; command = $cmd + $h.State; timeout = 5 })
      $list += [PSCustomObject]$entry
      $hooks | Add-Member -NotePropertyName $h.Event -NotePropertyValue $list -Force
      $changed = $true
    }
  } elseif ($hooks) {
    foreach ($h in $claudeHooks) {
      $list = @($hooks.($h.Event) | Where-Object { $_ })
      $keep = @($list | Where-Object { -not (& $isRayo $_) })
      if ($keep.Count -eq $list.Count) { continue }
      if ($keep.Count) { $hooks | Add-Member -NotePropertyName $h.Event -NotePropertyValue $keep -Force }
      else { $hooks.PSObject.Properties.Remove($h.Event) }
      $changed = $true
    }
    if (-not @($hooks.PSObject.Properties).Count) { $cfg.PSObject.Properties.Remove('hooks') }
  }
  if (-not $changed) { return }
  if (Test-Path $file) { Copy-Item $file "$file.bak-rayo" -Force }
  $json = ConvertTo-Json -InputObject $cfg -Depth 32
  [IO.File]::WriteAllText($file, $json, (New-Object Text.UTF8Encoding $false))
  if ($add) { "Hooks de Claude Code agregados (respaldo: $file.bak-rayo)" }
  else { "Hooks de Claude Code quitados (respaldo: $file.bak-rayo)" }
}

# Un archivo en uso (rayo abierto, OpenConsole de cada pestana) no se puede
# borrar, pero Windows deja renombrarlo: se aparta como .old y se limpia despues.
function Move-Aside($path) {
  if (Test-Path $path) {
    Rename-Item $path "$(Split-Path $path -Leaf).$([DateTime]::Now.Ticks).old" -Force
  }
}

# conpty.dll + OpenConsole.exe del paquete NuGet oficial, en cache bajo target\.
function Get-Conpty {
  $cache = Join-Path $PSScriptRoot "target\conpty\$conptyVer"
  $dll = Join-Path $cache 'conpty.dll'
  $oc = Join-Path $cache 'OpenConsole.exe'
  if (-not ((Test-Path $dll) -and (Test-Path $oc))) {
    $tmp = Join-Path $cache 'pkg'
    New-Item -ItemType Directory -Force $tmp | Out-Null
    $zip = Join-Path $cache 'pkg.zip'
    $url = "https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/$conptyVer/microsoft.windows.console.conpty.$conptyVer.nupkg"
    Invoke-WebRequest $url -OutFile $zip -UseBasicParsing
    Expand-Archive $zip $tmp -Force
    Copy-Item (Join-Path $tmp 'runtimes\win-x64\native\conpty.dll') $dll
    Copy-Item (Join-Path $tmp 'build\native\runtimes\x64\OpenConsole.exe') $oc
    Remove-Item $tmp, $zip -Recurse -Force
  }
  foreach ($f in $dll, $oc) {
    $sig = Get-AuthenticodeSignature $f
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'CN=Microsoft Corporation') {
      Remove-Item $f -Force
      throw "$f no tiene firma valida de Microsoft"
    }
  }
  @($dll, $oc)
}

if ($Uninstall) {
  if (-not $NoClaudeHooks) { Set-ClaudeHooks $false }
  if (Test-Path $lnk) { Remove-Item $lnk -Force }
  if (Test-Path $appPaths) { Remove-Item $appPaths -Recurse -Force }
  Remove-Menus
  foreach ($f in @('rayo.exe') + $conptyFiles) { Move-Aside (Join-Path $dir $f) }
  Get-ChildItem $dir -Filter '*.old' -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
  if ((Test-Path $dir) -and -not (Get-ChildItem $dir)) { Remove-Item $dir -Force }
  'rayo desinstalado. La config en %APPDATA%\rayo se conserva.'
  return
}

if ($Update) {
  # Mantener lo elegido en la instalacion anterior.
  $NoConpty = -not (Test-Path (Join-Path $dir 'conpty.dll'))
  $NoContextMenu = -not (Test-Path $menus[0].Key)
  $NoClaudeHooks = $true
  $ErrorActionPreference = 'Continue'
  # Solo con el arbol limpio y sin divergir: nunca pisar trabajo local.
  $dirty = git -C $PSScriptRoot status --porcelain --untracked-files=no
  if (-not $dirty) { git -C $PSScriptRoot pull --ff-only --quiet 2>&1 | Out-Null }
  $ErrorActionPreference = 'Stop'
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
  # Autoupdate: carpeta del repo y commit compilado, grabados en el exe.
  if (-not $NoAutoUpdate) {
    $commit = git -C $PSScriptRoot rev-parse HEAD 2>$null
    if ($commit) { $env:RAYO_SRC = $PSScriptRoot; $env:RAYO_COMMIT = $commit }
  }
  # cargo escribe el progreso en stderr; Windows PowerShell lo toma como error si se redirige.
  $ErrorActionPreference = 'Continue'
  try {
    # target-dir aparte: no invalida los builds normales de desarrollo.
    cargo build --release --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml') --target-dir (Join-Path $PSScriptRoot 'target\dist')
    if ($LASTEXITCODE) { throw 'cargo build fallo' }
  } finally {
    Remove-Item Env:CARGO_ENCODED_RUSTFLAGS
    Remove-Item Env:RAYO_SRC, Env:RAYO_COMMIT -ErrorAction SilentlyContinue
    $ErrorActionPreference = 'Stop'
  }
}
if (-not (Test-Path $src)) { throw "No existe $src (compilar primero)" }

New-Item -ItemType Directory -Force $dir | Out-Null
# Copias viejas que ya no esten en uso.
Get-ChildItem $dir -Filter '*.old' | Remove-Item -Force -ErrorAction SilentlyContinue
Move-Aside $exe
Copy-Item $src $exe
if ($NoConpty) {
  foreach ($f in $conptyFiles) { Move-Aside (Join-Path $dir $f) }
} else {
  foreach ($f in Get-Conpty) {
    $dst = Join-Path $dir (Split-Path $f -Leaf)
    if ((Test-Path $dst) -and (Get-FileHash $dst).Hash -eq (Get-FileHash $f).Hash) { continue }
    Move-Aside $dst
    Copy-Item $f $dst
  }
}
Get-ChildItem $dir -Filter '*.old' | Remove-Item -Force -ErrorAction SilentlyContinue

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

if (-not $NoClaudeHooks) { Set-ClaudeHooks $true }

$kb = [math]::Round((Get-Item $exe).Length / 1KB)
"rayo instalado: $exe ($kb KB)"
if (-not $NoConpty) { "ConPTY $conptyVer junto al exe (-NoConpty para usar el de Windows)" }
'Buscalo como "rayo" en Inicio o con Win+R. Para anclarlo: click derecho > Anclar a la barra de tareas.'
