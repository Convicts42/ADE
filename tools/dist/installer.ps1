# Installe Atlas Editor pour toi seul (sans droits d'administrateur) :
#   - copie atlas-editor.exe et atlas-editor-serve.exe dans %LOCALAPPDATA%\Programs\Atlas Editor ;
#   - ajoute « Atlas Editor » au menu Démarrer ;
#   - avec -Desktop, un raccourci sur le Bureau aussi ;
#   - retire Zyvro, l'ancien nom d'Atlas Editor, s'il est installé (sa liste
#     de projets est reprise par Atlas Editor à son premier lancement).
# Une version déjà installée est remplacée ; tes projets et leurs journaux
# (dans chaque projet, .zyvro\) ne sont pas touchés, ni la liste des projets
# ouverts (%APPDATA%\Atlas Editor). Ensuite, Atlas Editor se met à jour seul
# depuis les releases GitHub.
#
#   powershell -ExecutionPolicy Bypass -File installer.ps1 [-Desktop] [-Uninstall]

param([switch]$Desktop, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'

$target = Join-Path $env:LOCALAPPDATA 'Programs\Atlas Editor'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Atlas Editor.lnk'
$desk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Atlas Editor.lnk'
# L'ancien nom.
$oldTarget = Join-Path $env:LOCALAPPDATA 'Programs\Zyvro'
$oldLinks = @((Join-Path ([Environment]::GetFolderPath('Programs')) 'Zyvro.lnk'), (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Zyvro.lnk'))

function Test-Running($dir, $name) {
    @(Get-Process -Name $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir\*" }).Count -gt 0
}

if (Test-Running $target 'atlas-editor') {
    Write-Host "Atlas Editor tourne depuis $target : quitte-le d'abord (clic droit sur son icône › Quitter Atlas Editor), puis relance l'installation."
    exit 1
}

if ($Uninstall) {
    Remove-Item -Force -ErrorAction SilentlyContinue $menu, $desk
    if (Test-Path $target) { Remove-Item -Recurse -Force $target }
    Write-Host "Atlas Editor est désinstallé. Tes projets gardent leur journal (.zyvro\) ; %APPDATA%\Atlas Editor garde la liste des projets."
    exit 0
}

New-Item -ItemType Directory -Force $target | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'atlas-editor.exe'), (Join-Path $PSScriptRoot 'atlas-editor-serve.exe') $target -Force

$shell = New-Object -ComObject WScript.Shell
$links = @($menu)
if ($Desktop) { $links += $desk }
foreach ($path in $links) {
    $link = $shell.CreateShortcut($path)
    $link.TargetPath = Join-Path $target 'atlas-editor.exe'
    $link.WorkingDirectory = $target
    $link.Description = 'Atlas Editor : tes agents écrivent le code, tu diriges'
    $link.Save()
}

# Zyvro, l'ancien nom : ses raccourcis et ses fichiers partent, s'il ne tourne plus.
if (Test-Path $oldTarget) {
    if (Test-Running $oldTarget 'zyvro') {
        Write-Host "Zyvro (l'ancien nom) tourne encore : quitte-le, puis supprime $oldTarget et ses raccourcis."
    } else {
        Remove-Item -Force -ErrorAction SilentlyContinue $oldLinks
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $oldTarget
        Write-Host "Zyvro, l'ancien nom d'Atlas Editor, est retiré ; Atlas Editor reprend ta liste de projets."
    }
}

$version = (Get-Item (Join-Path $target 'atlas-editor.exe')).VersionInfo.ProductVersion
Write-Host "Atlas Editor $version est installé dans $target, avec « Atlas Editor » dans le menu Démarrer."
Write-Host "Premier lancement sur un projet : & `"$target\atlas-editor.exe`" D:\chemin\du\projet"
Write-Host "Ensuite, le menu Démarrer rouvre les projets de la dernière fois ; « + » en ouvre d'autres."
