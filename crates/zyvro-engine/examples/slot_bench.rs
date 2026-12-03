//! Mesure ce que les emplacements de travail font gagner aux builds Rust.
//!
//! ```text
//! cargo run --release -p zyvro-engine --example slot_bench -- <dossier vide> [fonctions]
//! ```
//!
//! Le banc fabrique un petit workspace (une grosse crate `lourd`, une crate
//! `appli` qui en dépend), puis enchaîne deux tâches qui ne touchent que
//! `appli`, comme Atlas Editor : la première s'installe dans un emplacement, build,
//! committe et fusionne ; la seconde reprend le même emplacement et build à
//! son tour. Pour comparer, la seconde tâche est aussi buildée dans un
//! worktree neuf, comme avant les emplacements.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use zyvro_core::ids::TaskId;
use zyvro_engine::git::{self, MergeOutcome};

fn run(dir: &Path, program: &str, args: &[&str]) {
    let out = Command::new(program).args(args).current_dir(dir).output().expect(program);
    assert!(out.status.success(), "{program} {args:?} : {}", String::from_utf8_lossy(&out.stderr));
}

/// `cargo build` dans `dir`, avec un `target/` à lui (pas celui d'Atlas Editor) ;
/// renvoie la durée et les crates recompilées.
fn build(dir: &Path) -> (f64, Vec<String>) {
    let start = Instant::now();
    let out = Command::new("cargo")
        .args(["build", "--message-format=short"])
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env("CARGO_TARGET_DIR", dir.join("target"))
        // sccache, s'il est réglé sur la machine, masquerait l'effet des emplacements.
        .env_remove("RUSTC_WRAPPER")
        .env("RUSTC_WRAPPER", "")
        .output()
        .expect("cargo");
    assert!(out.status.success(), "cargo build : {}", String::from_utf8_lossy(&out.stderr));
    let log = String::from_utf8_lossy(&out.stderr);
    let mut compiled: Vec<String> =
        log.lines().filter_map(|l| l.trim_start().strip_prefix("Compiling ")).map(|l| l.split_whitespace().next().unwrap_or("").to_owned()).collect();
    compiled.sort();
    compiled.dedup();
    (start.elapsed().as_secs_f64(), compiled)
}

fn main() {
    let mut args = std::env::args().skip(1);
    // Absolu, comme la racine d'un projet ouvert par Atlas Editor : Git résout les
    // chemins de worktree depuis la racine du dépôt.
    let root = std::path::absolute(args.next().expect("dossier")).unwrap();
    let functions: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(3000);
    assert!(!root.exists() || std::fs::read_dir(&root).unwrap().next().is_none(), "le dossier doit être vide");
    std::fs::create_dir_all(root.join("lourd/src")).unwrap();
    std::fs::create_dir_all(root.join("appli/src")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\"lourd\", \"appli\"]\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("lourd/Cargo.toml"), "[package]\nname = \"lourd\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    let mut code = String::new();
    for i in 0..functions {
        code.push_str(&format!(
            "pub fn f{i}(v: &[u64]) -> u64 {{ v.iter().map(|x| x.wrapping_mul({i}).rotate_left({r})).fold({i}, |a, b| a ^ b) }}\n",
            r = i % 63
        ));
    }
    std::fs::write(root.join("lourd/src/lib.rs"), code).unwrap();
    std::fs::write(
        root.join("appli/Cargo.toml"),
        "[package]\nname = \"appli\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nlourd = { path = \"../lourd\" }\n",
    )
    .unwrap();
    std::fs::write(root.join("appli/src/main.rs"), "fn main() { println!(\"{}\", lourd::f1(&[1, 2, 3])); }\n").unwrap();
    std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
    run(&root, "git", &["init", "-q", "-b", "main"]);
    run(&root, "git", &["config", "user.name", "banc"]);
    run(&root, "git", &["config", "user.email", "banc@localhost"]);
    std::fs::create_dir_all(root.join(".git/info")).unwrap();
    std::fs::write(root.join(".git/info/exclude"), "/.zyvro/\n").unwrap();
    run(&root, "git", &["add", "."]);
    run(&root, "git", &["commit", "-q", "-m", "Départ"]);
    let everyone = |_: TaskId| true;

    // Tâche 1 : un emplacement neuf, build froid, un changement dans `appli`, fusion.
    let slot = git::take_slot(&root, TaskId(1), 2, &everyone).unwrap().unwrap();
    let (cold, cold_crates) = build(&slot);
    std::fs::write(slot.join("appli/src/main.rs"), "fn main() { println!(\"{}\", lourd::f2(&[1, 2, 3])); }\n").unwrap();
    run(&slot, "git", &["commit", "-qam", "Tâche 1"]);
    assert!(matches!(git::merge_task(&root, TaskId(1), "Tâche 1"), MergeOutcome::Merged { .. }));
    git::cleanup_task(&root, TaskId(1));

    // Tâche 2 : le même emplacement, sur main à jour, puis son changement.
    let again = git::take_slot(&root, TaskId(2), 2, &everyone).unwrap().unwrap();
    assert_eq!(again, slot);
    std::fs::write(slot.join("appli/src/main.rs"), "fn main() { println!(\"{}\", lourd::f3(&[1, 2, 3])); }\n").unwrap();
    let (warm, warm_crates) = build(&slot);

    // Comme avant : la tâche 2 dans un worktree neuf.
    let fresh = root.join(".zyvro/worktrees/T-2-neuf");
    run(&root, "git", &["worktree", "add", "-q", "--detach", &fresh.display().to_string(), "HEAD"]);
    std::fs::write(fresh.join("appli/src/main.rs"), "fn main() { println!(\"{}\", lourd::f3(&[1, 2, 3])); }\n").unwrap();
    let (again_cold, again_crates) = build(&fresh);

    println!("workspace    {functions} fonctions dans « lourd », « appli » en dépend");
    println!("tâche 1      emplacement neuf : {cold:.1} s, recompile {}", cold_crates.join(", "));
    println!("tâche 2      même emplacement : {warm:.1} s, recompile {}", warm_crates.join(", "));
    println!("sans emplacement, worktree neuf : {again_cold:.1} s, recompile {}", again_crates.join(", "));
}
