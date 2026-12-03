# Publie une version d'Atlas Editor : change la version du workspace, commite,
# pose le tag « v<version> » et pousse le tout. GitHub Actions construit alors
# l'app pour Windows et macOS et publie la release (.github/workflows/release.yml) ;
# les Atlas Editor installés s'y mettent à jour seuls.
#
#   powershell -ExecutionPolicy Bypass -File tools\release.ps1 0.2.0
#   powershell -ExecutionPolicy Bypass -File tools\release.ps1 0.2.0 -NoPush   (tout sauf pousser)

param(
    [Parameter(Mandatory = $true)][string]$Version,
    [switch]$NoPush
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "La version s'écrit 0.2.0 (trois nombres)." }
$current = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if ([version]$Version -le [version]$current) { throw "La version $Version n'est pas plus récente que $current." }
if (git status --porcelain --untracked-files=no) { throw "Des modifications ne sont pas commitées : commite-les d'abord." }
$branch = (git branch --show-current).Trim()
if ($branch -ne 'main') { throw "Une release part de main (tu es sur $branch)." }
if (git tag --list "v$Version") { throw "Le tag v$Version existe déjà." }

# La version du workspace (crates zyvro, zyvro-core, zyvro-engine), puis Cargo.lock.
$toml = [System.IO.File]::ReadAllText("$root\Cargo.toml")
$toml = $toml -replace "(?m)^version = `"$([regex]::Escape($current))`"", "version = `"$Version`""
[System.IO.File]::WriteAllText("$root\Cargo.toml", $toml)
cargo check -q -p zyvro-core
if ($LASTEXITCODE -ne 0) { throw "cargo check a échoué après le changement de version." }

git add Cargo.toml Cargo.lock
git commit -q -m "Version $Version"
git tag -a "v$Version" -m "Atlas Editor $Version"
Write-Host "Version $Version commitée et taguée (v$Version)."

if ($NoPush) {
    Write-Host "Pour publier : git push origin main v$Version"
} else {
    git push origin main "v$Version"
    Write-Host "Poussé : GitHub construit Windows et macOS, puis publie la release (onglet Actions du dépôt)."
}
