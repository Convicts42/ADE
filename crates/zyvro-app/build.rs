//! Sous Windows : l'icône d'Atlas Editor et ses informations de version dans
//! l'exécutable (Explorateur, barre des tâches, Propriétés › Détails).

fn main() {
    println!("cargo:rerun-if-changed=resources/atlas-editor.rc");
    println!("cargo:rerun-if-changed=resources/atlas-editor.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let part = |key: &str| std::env::var(key).unwrap_or_else(|_| "0".into());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let defines = [
        format!("ZYVRO_MAJOR={}", part("CARGO_PKG_VERSION_MAJOR")),
        format!("ZYVRO_MINOR={}", part("CARGO_PKG_VERSION_MINOR")),
        format!("ZYVRO_PATCH={}", part("CARGO_PKG_VERSION_PATCH")),
        format!("ZYVRO_VERSION=\"{version}\""),
    ];
    embed_resource::compile("resources/atlas-editor.rc", &defines).manifest_optional().unwrap();
}
