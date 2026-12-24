# Installs the .msi as anyone would, checks that it works, installs on top again and removes it.
# With the .msi of the previous version as well, it first tries updating from that one. Only used on
# GitHub: it really installs.
#
# installer/test.ps1 out/bonfire-0.3.7.msi out/bonfire-0.3.7.exe previous/bonfire-0.3.6.msi
param([string]$Msi, [string]$Exe, [string]$Old)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This really installs bonfire: it is only for GitHub.' }

$home_ = Join-Path $env:LOCALAPPDATA 'Programs\bonfire'
$program = Join-Path $home_ 'bonfire.exe'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'bonfire.lnk'
$servers = Join-Path $env:USERPROFILE 'bonfire'

function Invoke-Msi([string]$What, [string]$How = '/qn', [string]$File = $Msi) {
  $log = Join-Path $env:RUNNER_TEMP 'msi.log'
  $done = Start-Process msiexec -ArgumentList $What, "`"$(Resolve-Path $File)`"", $How, '/norestart', '/l*v', "`"$log`"" -Wait -PassThru
  if ($done.ExitCode) { Get-Content $log -Tail 60; throw "msiexec $What ended with $($done.ExitCode)" }
}
function Get-Bonfire { Get-Process bonfire -ErrorAction SilentlyContinue | Where-Object Path -eq $program | Select-Object -First 1 }
function Get-Entry {
  'HKCU:', 'HKLM:' | ForEach-Object { Get-ItemProperty "$_\Software\Microsoft\Windows\CurrentVersion\Uninstall\*" -ErrorAction SilentlyContinue } |
    Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'bonfire' }
}
function Assert([bool]$Good, [string]$What) {
  if (-not $Good) { throw "No: $What" }
  Write-Host "good: $What"
}

New-Item -ItemType Directory -Force $servers | Out-Null
Set-Content (Join-Path $servers 'world.txt') 'this is not touched'

# What whoever already has it does. For Windows it is not the same as installing one twice: it is
# another program, which has to take the place of the previous one.
if ($Old) {
  $before, $now = $Old, $Msi | ForEach-Object { [regex]::Match((Split-Path -Leaf $_), '\d+(\.\d+)+').Value }
  Invoke-Msi '/i' -File $Old
  $entry = @(Get-Entry)
  Assert ($entry.Count -eq 1 -and $entry[0].DisplayVersion -eq $before) "the previous version is installed ($($entry.DisplayVersion))"
  Invoke-Msi '/i'
  $entry = @(Get-Entry)
  Assert ($entry.Count -eq 1 -and $entry[0].DisplayVersion -eq $now) "the new one takes its place in Installed apps ($($entry.DisplayVersion))"
  Assert ((Get-FileHash $program).Hash -eq (Get-FileHash $Exe).Hash) 'and its program is the new one'
  Assert (Test-Path $link) 'it is still in the Start menu'
  Assert ((Get-Content (Join-Path $servers 'world.txt')) -eq 'this is not touched') 'and the servers are as they were'
  # The rest starts with nothing installed, like the first time.
  Invoke-Msi '/x'
  Assert (-not (Test-Path $home_) -and -not (Get-Entry)) 'after updating it is also removed whole'
}

Invoke-Msi '/i'
Assert ((Get-FileHash $program).Hash -eq (Get-FileHash $Exe).Hash) 'it installs the signed program, as it is'
Assert (Test-Path $link) 'it is in the Start menu'

Assert (-not (Get-Bonfire)) 'in silent mode it does not open'
$entry = @(Get-Entry)
Assert ($entry.Count -eq 1 -and $entry[0].Publisher -eq 'feliivk') "it shows up once in Installed apps ($($entry.DisplayVersion))"

# What a half-done update leaves. And on a double click, which is visible, it also opens.
Set-Content "$program.viejo" 'old'
Invoke-Msi '/i' '/passive'
Assert (Test-Path $program) 'it can be installed on top'
Start-Sleep -Seconds 15
$open = Get-Bonfire
Assert ($null -ne $open) 'when it finishes, it opens'
Assert ($open.MainWindowTitle -eq 'bonfire') "it has its window ('$($open.MainWindowTitle)')"
Stop-Process -Id $open.Id -Force
$open.WaitForExit()

# From Downloads, with what a page could leave next to it to slip in code of its own.
$downloads = New-Item -ItemType Directory (Join-Path $env:RUNNER_TEMP 'downloads')
$loose = Join-Path $downloads 'bonfire.exe'
Copy-Item $Exe $loose
Copy-Item "$env:SystemRoot\System32\pdh.dll" $downloads
Set-Content "$loose.local" ''
Set-Content "$loose.manifest" '<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><assemblyIdentity type="win32" name="x" version="1.0.0.0"/><file name="pdh.dll"/></assembly>'
$running = Start-Process $loose -PassThru
Start-Sleep -Seconds 10
$loaded = @((Get-Process -Id $running.Id).Modules.FileName)
Assert (@($loaded -like '*\pdh.dll').Count -eq 1) "it loads pdh.dll, among $($loaded.Count) libraries"
Assert (-not ($loaded | Where-Object { $_ -like "$downloads\*" -and $_ -ne $loose })) 'and none comes from the folder it is in'
Stop-Process -Id $running.Id -Force
$running.WaitForExit()

Invoke-Msi '/x'
Assert (-not (Test-Path $home_)) 'once removed, nothing of its own is left'
Assert (-not (Test-Path $link)) 'nor in the Start menu'
Assert (-not (Get-Entry)) 'nor in Installed apps'
Assert (Test-Path (Join-Path $servers 'world.txt')) 'and the servers are still there'
