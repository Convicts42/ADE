# Le build de production d'Atlas Editor pour Windows : compile avec le profil
# « dist » (LTO complète), assemble dist\AtlasEditor-<version>-windows-x64\ et le zippe.
#
#   powershell -ExecutionPolicy Bypass -File tools\dist.ps1
#
# Contenu : atlas-editor.exe (l'app), atlas-editor-serve.exe (le moteur sans interface),
# installer.ps1, LISEZMOI.txt.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$name = "AtlasEditor-$version-windows-x64"
$out = Join-Path $root "dist\$name"

Write-Host "Atlas Editor $version : compilation (profil dist, LTO complète)…"
$started = Get-Date
cargo build --profile dist -p zyvro -p zyvro-engine --bin atlas-editor --bin atlas-editor-serve
if ($LASTEXITCODE -ne 0) { throw "la compilation a échoué" }
$took = [int]((Get-Date) - $started).TotalSeconds

if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item target\dist\atlas-editor.exe, target\dist\atlas-editor-serve.exe $out
Copy-Item tools\dist\installer.ps1 $out
$commit = (git rev-parse --short HEAD).Trim()
(Get-Content tools\dist\LISEZMOI.txt -Raw -Encoding utf8).Replace('{version}', $version).Replace('{commit}', $commit) |
    Set-Content (Join-Path $out 'LISEZMOI.txt') -Encoding utf8

$zip = Join-Path $root "dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $out -DestinationPath $zip

$exe = Get-Item (Join-Path $out 'atlas-editor.exe')
Write-Host ""
Write-Host "Prêt en $took s : $zip"
Write-Host ("  atlas-editor.exe       {0:N1} Mo · version {1} · commit {2}" -f ($exe.Length / 1MB), $exe.VersionInfo.ProductVersion, $commit)
Write-Host ("  atlas-editor-serve.exe {0:N1} Mo" -f ((Get-Item (Join-Path $out 'atlas-editor-serve.exe')).Length / 1MB))
Write-Host ("  archive         {0:N1} Mo" -f ((Get-Item $zip).Length / 1MB))
