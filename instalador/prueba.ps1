# Instala el .msi como lo haría cualquiera, mira que funcione, instala encima otra vez y
# lo quita. Solo se usa en GitHub: instala de verdad.
#
#   instalador/prueba.ps1 out/bonfire-0.3.7.msi out/bonfire-0.3.7.exe
param([string]$Msi, [string]$Exe)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'Esto instala bonfire de verdad: solo es para GitHub.' }

$home_ = Join-Path $env:LOCALAPPDATA 'Programs\bonfire'
$program = Join-Path $home_ 'bonfire.exe'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'bonfire.lnk'
$servers = Join-Path $env:USERPROFILE 'bonfire'

function Invoke-Msi([string]$What, [string]$How = '/qn') {
  $log = Join-Path $env:RUNNER_TEMP 'msi.log'
  $done = Start-Process msiexec -ArgumentList $What, "`"$(Resolve-Path $Msi)`"", $How, '/norestart', '/l*v', "`"$log`"" -Wait -PassThru
  if ($done.ExitCode) { Get-Content $log -Tail 60; throw "msiexec $What acabó con $($done.ExitCode)" }
}
function Get-Bonfire { Get-Process bonfire -ErrorAction SilentlyContinue | Where-Object Path -eq $program | Select-Object -First 1 }
function Get-Entry {
  'HKCU:', 'HKLM:' | ForEach-Object { Get-ItemProperty "$_\Software\Microsoft\Windows\CurrentVersion\Uninstall\*" -ErrorAction SilentlyContinue } |
    Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'bonfire' }
}
function Assert([bool]$Good, [string]$What) {
  if (-not $Good) { throw "No: $What" }
  Write-Host "bien: $What"
}

New-Item -ItemType Directory -Force $servers | Out-Null
Set-Content (Join-Path $servers 'mundo.txt') 'esto no se toca'

Invoke-Msi '/i'
Assert ((Get-FileHash $program).Hash -eq (Get-FileHash $Exe).Hash) 'instala el programa firmado, tal cual'
Assert (Test-Path $link) 'está en el menú Inicio'

Assert (-not (Get-Bonfire)) 'en silencio no se abre'
$entry = @(Get-Entry)
Assert ($entry.Count -eq 1 -and $entry[0].Publisher -eq 'feliivk') "sale una vez en Aplicaciones instaladas ($($entry.DisplayVersion))"

# Lo que deja una actualización a medias. Y con doble clic, que se ve, además se abre.
Set-Content "$program.viejo" 'viejo'
Invoke-Msi '/i' '/passive'
Assert (Test-Path $program) 'se puede instalar encima'
Start-Sleep -Seconds 15
$open = Get-Bonfire
Assert ($null -ne $open) 'al terminar se abre solo'
Assert ($open.MainWindowTitle -eq 'bonfire') "tiene su ventana («$($open.MainWindowTitle)»)"
Stop-Process -Id $open.Id -Force
$open.WaitForExit()

# Desde Descargas, con lo que podría dejar al lado una página para colar código suyo.
$downloads = New-Item -ItemType Directory (Join-Path $env:RUNNER_TEMP 'descargas')
$loose = Join-Path $downloads 'bonfire.exe'
Copy-Item $Exe $loose
Copy-Item "$env:SystemRoot\System32\pdh.dll" $downloads
Set-Content "$loose.local" ''
Set-Content "$loose.manifest" '<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><assemblyIdentity type="win32" name="x" version="1.0.0.0"/><file name="pdh.dll"/></assembly>'
$running = Start-Process $loose -PassThru
Start-Sleep -Seconds 10
$loaded = @((Get-Process -Id $running.Id).Modules.FileName)
Assert (@($loaded -like '*\pdh.dll').Count -eq 1) "carga pdh.dll, entre $($loaded.Count) bibliotecas"
Assert (-not ($loaded | Where-Object { $_ -like "$downloads\*" -and $_ -ne $loose })) 'y ninguna es de la carpeta en la que está'
Stop-Process -Id $running.Id -Force
$running.WaitForExit()

Invoke-Msi '/x'
Assert (-not (Test-Path $home_)) 'al quitarlo no deja nada suyo'
Assert (-not (Test-Path $link)) 'ni en el menú Inicio'
Assert (-not (Get-Entry)) 'ni en Aplicaciones instaladas'
Assert (Test-Path (Join-Path $servers 'mundo.txt')) 'y los servidores siguen en su sitio'
