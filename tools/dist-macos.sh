#!/bin/bash
# Le build d'Atlas Editor pour macOS, à lancer sur le Mac lui-même : compile
# avec le profil « dist » (LTO complète), assemble « dist/Atlas Editor.app »
# (icône, Info.plist, signature locale) et le zippe. Avec --install, l'app va
# dans /Applications.
#
#   ./tools/dist-macos.sh              # dist/Atlas Editor.app et dist/AtlasEditor-<version>-macos-<arch>.zip
#   ./tools/dist-macos.sh --install    # puis /Applications/Atlas Editor.app
#   ./tools/dist-macos.sh --universal  # Apple Silicon et Intel dans la même app
#                                      # (AtlasEditor-<version>-macos-universal.zip, celle des releases)
#
# Il faut les outils en ligne de commande d'Apple (xcode-select --install) et
# Rust (rustup). GPUI compile ses shaders au lancement : Xcode complet n'est
# pas nécessaire. Les variables s'écrivent ${x} : collée à « … » ou à un
# accent, $x se lit autrement selon la langue du shell.

set -euo pipefail
cd "$(dirname "$0")/.."

install=false
universal=false
for arg in "$@"; do
    case "${arg}" in
        --install) install=true ;;
        --universal) universal=true ;;
        *) echo "Option inconnue : ${arg}" >&2; exit 2 ;;
    esac
done

say() { printf '\033[1m%s\033[0m\n' "$*"; }
fail() { printf 'Erreur : %s\n' "$*" >&2; exit 1; }

[[ "$(uname)" == "Darwin" ]] || fail "ce script se lance sur un Mac (sous Windows : tools/dist.ps1)."
xcode-select -p >/dev/null 2>&1 || fail "les outils en ligne de commande d'Apple manquent : lance « xcode-select --install », puis relance ce script."
command -v cargo >/dev/null 2>&1 || fail "Rust manque : installe-le avec « curl https://sh.rustup.rs -sSf | sh », ouvre un nouveau terminal, puis relance ce script."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
if ${universal}; then arch=universal; fi
commit=$(git rev-parse --short HEAD 2>/dev/null || echo "?")
app="dist/Atlas Editor.app"
bins=(atlas-editor atlas-editor-serve)

say "Atlas Editor ${version} (${arch}, commit ${commit}) : compilation (profil dist, LTO complète)"
started=$(date +%s)
if ${universal}; then
    rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
        cargo build --profile dist --target "${target}" -p zyvro -p zyvro-engine --bin atlas-editor --bin atlas-editor-serve
    done
    mkdir -p target/dist
    for bin in "${bins[@]}"; do
        lipo -create "target/aarch64-apple-darwin/dist/${bin}" "target/x86_64-apple-darwin/dist/${bin}" -output "target/dist/${bin}"
    done
else
    cargo build --profile dist -p zyvro -p zyvro-engine --bin atlas-editor --bin atlas-editor-serve
fi
took=$(( $(date +%s) - started ))

say "Assemblage de ${app}"
rm -rf "${app}"
mkdir -p "${app}/Contents/MacOS" "${app}/Contents/Resources"
for bin in "${bins[@]}"; do
    cp "target/dist/${bin}" "${app}/Contents/MacOS/"
done

# L'icône : toutes les tailles de la grille d'Apple, tirées du dessin 1024 px.
iconset="$(mktemp -d)/atlas-editor.iconset"
mkdir -p "${iconset}"
source_png=crates/zyvro-app/resources/atlas-editor-mac.png
for size in 16 32 128 256 512; do
    sips -z "${size}" "${size}" "${source_png}" --out "${iconset}/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "${double}" "${double}" "${source_png}" --out "${iconset}/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "${iconset}" -o "${app}/Contents/Resources/atlas-editor.icns"

cat > "${app}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Atlas Editor</string>
    <key>CFBundleDisplayName</key><string>Atlas Editor</string>
    <key>CFBundleIdentifier</key><string>io.github.convicts42.atlas-editor</string>
    <key>CFBundleExecutable</key><string>atlas-editor</string>
    <key>CFBundleIconFile</key><string>atlas-editor</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${version}</string>
    <key>CFBundleVersion</key><string>${version} (${commit})</string>
    <key>CFBundleDevelopmentRegion</key><string>fr</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
    <key>NSHumanReadableCopyright</key><string>Licence MIT</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

# Une signature locale (« ad hoc ») : obligatoire sur Apple Silicon pour
# lancer un exécutable, sans compte développeur.
codesign --force --deep --sign - "${app}"

zip="dist/AtlasEditor-${version}-macos-${arch}.zip"
rm -f "${zip}"
ditto -c -k --keepParent "${app}" "${zip}"

say "Prêt en ${took} s : ${app}"
for bin in "${bins[@]}"; do
    printf '  %-20s %s\n' "${bin}" "$(du -h "${app}/Contents/MacOS/${bin}" | cut -f1)"
done
printf '  %-20s %s (%s)\n' "archive" "${zip}" "$(du -h "${zip}" | cut -f1)"

if ${install}; then
    if pgrep -f "/Applications/Atlas Editor.app/Contents/MacOS/atlas-editor" >/dev/null; then
        fail "Atlas Editor tourne : quitte-le (⌘Q) puis relance « ./tools/dist-macos.sh --install »."
    fi
    rm -rf "/Applications/Atlas Editor.app"
    cp -R "${app}" /Applications/
    say "Installé : /Applications/Atlas Editor.app (Launchpad, Spotlight, ou « open -a \"Atlas Editor\" »)."
fi
