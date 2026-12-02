# Installe Zyvro pour toi seul (sans droits d'administrateur) :
#   - copie zyvro.exe et zyvro-serve.exe dans %LOCALAPPDATA%\Programs\Zyvro ;
#   - ajoute « Zyvro » au menu Démarrer ;
#   - avec -Desktop, un raccourci sur le Bureau aussi.
# Une version déjà installée est remplacée ; tes projets et leurs journaux
# (dans chaque projet, .zyvro\) ne sont pas touchés, ni la liste des projets
# ouverts (%APPDATA%\Zyvro).
#
#   powershell -ExecutionPolicy Bypass -File installer.ps1 [-Desktop] [-Uninstall]

param([switch]$Desktop, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$target = Join-Path $env:LOCALAPPDATA 'Programs\Zyvro'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Zyvro.lnk'
$desk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Zyvro.lnk'

function Test-Running {
    @(Get-Process -Name zyvro -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$target\*" }).Count -gt 0
}

if (Test-Running) {
    Write-Host "Zyvro tourne depuis $target : quitte-le d'abord (clic droit sur son icône › Quitter Zyvro), puis relance l'installation."
    exit 1
}

if ($Uninstall) {
    Remove-Item -Force -ErrorAction SilentlyContinue $menu, $desk
    if (Test-Path $target) { Remove-Item -Recurse -Force $target }
    Write-Host "Zyvro est désinstallé. Tes projets gardent leur journal (.zyvro\) ; %APPDATA%\Zyvro garde la liste des projets."
    exit 0
}

New-Item -ItemType Directory -Force $target | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'zyvro.exe'), (Join-Path $PSScriptRoot 'zyvro-serve.exe') $target -Force

$shell = New-Object -ComObject WScript.Shell
$links = @($menu)
if ($Desktop) { $links += $desk }
foreach ($path in $links) {
    $link = $shell.CreateShortcut($path)
    $link.TargetPath = Join-Path $target 'zyvro.exe'
    $link.WorkingDirectory = $target
    $link.Description = 'Zyvro : tes agents écrivent le code, tu diriges'
    $link.Save()
}

$version = (Get-Item (Join-Path $target 'zyvro.exe')).VersionInfo.ProductVersion
Write-Host "Zyvro $version est installé dans $target, avec « Zyvro » dans le menu Démarrer."
Write-Host "Premier lancement sur un projet : & `"$target\zyvro.exe`" D:\chemin\du\projet"
Write-Host "Ensuite, le menu Démarrer rouvre les projets de la dernière fois ; « + » en ouvre d'autres."
