//! Lit la CI d'un commit déjà poussé, comme Atlas Editor le fait après un push,
//! sans rien écrire nulle part : `cargo run -p zyvro-engine --example ci_probe -- <dossier> [commit]`.

use std::path::PathBuf;

use zyvro_core::remote::CiReport;
use zyvro_engine::{ci, git};

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("dossier du projet"));
    let commit = args.next().unwrap_or_else(|| {
        let out = std::process::Command::new("git").arg("-C").arg(&root).args(["rev-parse", "HEAD"]).output().expect("git");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    });
    println!("amont : {:?}", git::upstream(&root));
    println!("gh : {:?}", ci::ready(&root));
    let mut runs = ci::runs(&root, &commit).expect("runs");
    for run in &mut runs {
        ci::add_jobs(&root, run);
    }
    let log = runs.iter().find(|r| !r.passed()).and_then(|r| ci::failed_log(&root, r.id));
    let report = CiReport::of(runs, log);
    println!("{}", report.summary());
    println!("{report:#?}");
}
