//! Fabrique un projet de démonstration pour regarder l'interface dans tous
//! ses états, sans lancer un seul agent : intentions en discussion, plan à
//! lancer, question du manager, demande de permission, tâches en cours, en
//! relecture et fusionnées, livraison à valider, savoir, feuille de route.
//!
//! ```text
//! cargo run -p zyvro-engine --example ui_demo -- <dossier vide>
//! set ZYVRO_AGENTS=off & target\debug\zyvro.exe <dossier>
//! ```
//!
//! Lancer Atlas Editor avec `ZYVRO_AGENTS=off` : sinon le manager répondrait pour de vrai.

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use zyvro_core::Actor;
use zyvro_core::event::EventKind;
use zyvro_core::tools::*;
use zyvro_engine::Engine;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=Démo", "-c", "user.email=demo@zyvro.invalid"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?} : {}", String::from_utf8_lossy(&out.stderr));
}

fn call(e: &Engine, who: &Actor, tool: &str, input: Value) -> Value {
    match e.call(who, tool, input.clone()) {
        Ok(v) => v,
        Err(err) => panic!("{tool} par {who:?} : {err}\n{input}"),
    }
}

fn id(v: &Value, key: &str) -> String {
    v[key].as_str().map(str::to_owned).unwrap_or_else(|| panic!("pas de « {key} » dans {v}"))
}

fn main() {
    let dir = std::env::args().nth(1).expect("usage : ui_demo <dossier vide>");
    let root = Path::new(&dir);
    std::fs::create_dir_all(root.join("src/textures")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n").unwrap();
    std::fs::write(root.join("src/main.rs"), "mod textures;\n\nfn main() {\n    println!(\"démo\");\n}\n").unwrap();
    std::fs::write(root.join("src/textures/mod.rs"), "pub fn load(path: &str) -> Vec<u8> {\n    std::fs::read(path).unwrap_or_default()\n}\n").unwrap();
    std::fs::write(root.join("README.md"), "# Démo\n\nUn petit moteur de rendu pour regarder Atlas Editor.\n").unwrap();
    std::fs::write(root.join(".gitignore"), ".zyvro/\n").unwrap();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "Premier commit"]);

    let e = Engine::open(root).expect("ouverture du projet");
    let (h, m, sys) = (Actor::Human, Actor::Manager, Actor::System);

    // La feuille de route : un jalon dans chaque état.
    let jalons = [
        ("Rendu des textures en production", "Les textures se chargent sans relire le disque à chaque frame.", "Le chargeur et son cache ; pas le streaming.",
            vec!["Un cache LRU borné en mégaoctets", "load() passe par le cache", "hits et misses visibles dans le profiler"], vec![], "now"),
        ("Pluriels complets dans toutes les langues", "Chaque langue livrée accorde ses nombres correctement.", "",
            vec!["Règles CLDR testées pour chaque langue livrée", "Cas limites (0, décimaux) couverts", "L’arabe et ses six formes"], vec![], "now"),
        ("Visualiseur agréable à utiliser", "Un visualiseur qu’on garde ouvert toute la journée.", "Thème et raccourcis ; pas de nouveaux outils.",
            vec!["Thème sombre complet", "Aucune couleur codée en dur", "Raccourcis documentés"], vec![], "now"),
        ("Sauvegardes dans le cloud", "Une partie se reprend sur une autre machine.", "",
            vec!["Envoi et reprise d’une sauvegarde", "Conflit entre deux machines résolu sans perte"], vec!["R-1"], "next"),
        ("Portage Linux", "Le jeu tourne sous Linux.", "", vec!["Le jeu démarre sous Linux", "Les tests passent sous Linux"], vec![], "later"),
        ("Chargement des assets fiable", "Aucun plantage quand un fichier manque.", "",
            vec!["Message clair si le dossier assets manque", "Textures de secours pour un fichier absent"], vec![], "now"),
    ];
    for (title, goal, scope, criteria, deps, horizon) in jalons {
        call(&e, &h, ROADMAP_ADD, json!({ "title": title, "goal": goal, "scope": scope, "criteria": criteria, "depends_on": deps, "horizon": horizon }));
    }
    call(&e, &m, ROADMAP_ADD, json!({ "title": "Profilage mémoire du rendu", "goal": "Savoir où part la mémoire du rendu.", "criteria": ["Un rapport par frame des octets alloués par sous-système"], "horizon": "next" }));
    call(&e, &m, ROADMAP_UPDATE, json!({ "milestone": "R-6", "checks": [{ "criterion": 1, "met": true, "evidence": "testé sans dossier" }, { "criterion": 2, "met": true, "evidence": "damier magenta" }] }));
    call(&e, &h, ROADMAP_UPDATE, json!({ "milestone": "R-6", "status": "reached", "reason": "Livré, critères atteints" }));

    // 1. Une intention livrée, à valider.
    let i = id(&call(&e, &h, INTENT_SUBMIT, json!({ "text": "les tests des règles de pluriel sont trop maigres, il faudrait les renforcer", "milestone": "R-2" })), "intent");
    call(&e, &m, INTENT_UPDATE, json!({ "intent": i, "title": "Tests des règles de pluriel" }));
    call(&e, &m, INTENT_MESSAGE, json!({ "intent": i, "text": "Je propose **deux tâches** : couvrir les langues à trois formes, puis les cas limites (`0`, nombres décimaux)." }));
    let plan = call(&e, &m, PLAN_COMMIT, json!({ "intent": i, "tasks": [
        { "key": "trois", "title": "Couvrir les langues à trois formes", "brief": "Ajouter des tests pour ru, pl, uk.", "role": "implementer", "budget": 200000, "touches": ["src/i18n"] },
        { "key": "limites", "title": "Cas limites : zéro et décimaux", "brief": "Tester 0, 1.5, 21.", "role": "implementer", "budget": 150000, "depends_on": ["trois"], "touches": ["src/i18n"] },
    ]}));
    println!("plan : {plan}");
    call(&e, &h, PLAN_LAUNCH, json!({ "intent": i }));
    for t in tasks_of(&e, &i) {
        call(&e, &sys, TASK_UPDATE, json!({ "task": t, "stage": "running", "agent": format!("session-{t}") }));
        call(&e, &sys, TASK_UPDATE, json!({ "task": t, "stage": "review", "spent_add": 84000 }));
        call(&e, &sys, TASK_UPDATE, json!({ "task": t, "stage": "approved" }));
        call(&e, &sys, TASK_UPDATE, json!({ "task": t, "stage": "merged", "release_agent": true, "report": "Tests ajoutés et verts ; une règle polonaise corrigée au passage." }));
    }
    call(&e, &m, ROADMAP_UPDATE, json!({ "milestone": "R-2", "intent": i, "checks": [
        { "criterion": 1, "met": true, "evidence": "14 tests, ru, pl, uk" }, { "criterion": 2, "met": true, "evidence": "0, 1.5 et 21 testés" },
        { "criterion": 3, "met": false, "evidence": "l’arabe n’est pas encore fait" } ] }));
    call(&e, &m, INTENT_MESSAGE, json!({ "intent": i, "text": "Bilan : les deux tâches sont fusionnées.\n\n- 14 tests ajoutés\n- une **vraie erreur** corrigée dans la règle polonaise (`few` pour 22–24)\n\nTu peux valider la livraison." }));
    // Relancé parce que l'arabe manque : il ne peut pas le faire sans toi.
    call(&e, &m, INTENT_MESSAGE, json!({ "intent": i, "text": "L’arabe demande des données CLDR que le dépôt n’a pas : c’est à toi de dire si on les ajoute maintenant ou si le jalon s’arrête là." }));

    // 2. Une intention en cours : une tâche fusionnée, une en session, une en relecture.
    let i = id(&call(&e, &h, INTENT_SUBMIT, json!({ "text": "j'aimerais un cache LRU pour le chargeur de textures, on relit les mêmes fichiers à chaque frame" })), "intent");
    call(&e, &m, INTENT_UPDATE, json!({ "intent": i, "title": "Cache LRU des textures", "milestone": "R-1" }));
    call(&e, &m, INTENT_MESSAGE, json!({ "intent": i, "text": "Voici comment je vois les choses :\n\n1. un cache borné en **mégaoctets**, pas en nombre d'entrées ;\n2. une clé par chemin canonique ;\n3. des métriques (`hits`, `misses`) exposées au profiler.\n\n```rust\npub struct TextureCache { budget: usize, used: usize }\n```\n\nJe découpe en trois tâches." }));
    call(&e, &m, PLAN_COMMIT, json!({ "intent": i, "tasks": [
        { "key": "cache", "title": "Cache LRU borné en mémoire", "brief": "Implémenter TextureCache.", "role": "implementer", "budget": 300000, "touches": ["src/textures/cache.rs"] },
        { "key": "branche", "title": "Brancher le cache dans le chargeur", "brief": "load() passe par le cache.", "role": "implementer", "budget": 200000, "depends_on": ["cache"], "touches": ["src/textures/mod.rs"] },
        { "key": "metriques", "title": "Métriques du cache dans le profiler", "brief": "hits / misses.", "role": "implementer", "budget": 120000, "touches": ["src/profiler"] },
    ]}));
    call(&e, &h, PLAN_LAUNCH, json!({ "intent": i }));
    let ts = tasks_of(&e, &i);
    call(&e, &sys, TASK_UPDATE, json!({ "task": ts[0], "stage": "running", "agent": "session-cache" }));
    call(&e, &sys, TASK_UPDATE, json!({ "task": ts[0], "stage": "review", "spent_add": 142000 }));
    call(&e, &sys, TASK_UPDATE, json!({ "task": ts[0], "stage": "approved" }));
    call(&e, &sys, TASK_UPDATE, json!({ "task": ts[0], "stage": "merged", "release_agent": true, "report": "TextureCache avec éviction LRU, 9 tests." }));
    merge_demo(root, &ts[0], "Cache LRU borné en mémoire");
    call(&e, &sys, TASK_UPDATE, json!({ "task": ts[1], "stage": "running", "agent": "session-branche", "spent_add": 61000 }));
    call(&e, &sys, TASK_UPDATE, json!({ "task": ts[2], "stage": "running", "agent": "session-metriques" }));
    call(&e, &sys, TASK_UPDATE, json!({ "task": ts[2], "stage": "review", "spent_add": 97000 }));
    let ask = call(&e, &Actor::Agent("session-branche".into()), ASK_HUMAN, json!({
        "kind": "perm_shell", "task": ts[1], "title": "Lancer les benchmarks du chargeur",
        "body": "Je veux mesurer le gain du cache avant de passer en relecture.",
        "command": "cargo bench -p demo --bench textures",
        "facts": [ { "label": "Pourquoi", "text": "Vérifier que le cache réduit bien les lectures disque." }, { "label": "Risque", "text": "Aucun : lecture seule, quelques secondes." } ],
        "choices": [ { "key": "1", "label": "Autoriser", "recommended": true }, { "key": "2", "label": "Refuser" } ]
    }));
    println!("permission : {ask}");

    // 3. Un plan proposé, pas encore lancé.
    let i = id(&call(&e, &h, INTENT_SUBMIT, json!({ "text": "Ajoute un mode sombre au visualiseur de scènes" })), "intent");
    call(&e, &m, INTENT_UPDATE, json!({ "intent": i, "title": "Mode sombre du visualiseur", "milestone": "R-3" }));
    call(&e, &m, INTENT_MESSAGE, json!({ "intent": i, "text": "J'ai regardé le visualiseur : les couleurs sont codées en dur dans `viewer/ui.rs`. Je propose d'abord d'extraire une palette, puis d'ajouter le thème sombre et un raccourci pour basculer." }));
    call(&e, &m, PLAN_COMMIT, json!({ "intent": i, "tasks": [
        { "key": "palette", "title": "Extraire la palette du visualiseur", "brief": "Toutes les couleurs dans une palette.", "role": "implementer", "budget": 180000, "touches": ["src/viewer/palette.rs"] },
        { "key": "sombre", "title": "Thème sombre et bascule Ctrl+Maj+D", "brief": "Deuxième palette et raccourci.", "role": "implementer", "budget": 220000, "depends_on": ["palette"], "touches": ["src/viewer"] },
    ]}));

    // 4. Une question du manager.
    let i = id(&call(&e, &h, INTENT_SUBMIT, json!({ "text": "le jeu plante au démarrage quand le dossier assets est absent" })), "intent");
    call(&e, &m, INTENT_UPDATE, json!({ "intent": i, "title": "Crash sans dossier assets" }));
    let q = call(&e, &m, ASK_HUMAN, json!({
        "kind": "question", "intent": i, "title": "Que doit faire le jeu sans dossier assets ?",
        "body": "Le crash vient d'un `unwrap()` sur la racine des assets. Deux comportements sont possibles.",
        "choices": [
            { "key": "1", "label": "Message clair et sortie", "text": "Une fenêtre explique quoi réinstaller.", "recommended": true },
            { "key": "2", "label": "Démarrer quand même", "text": "Textures de secours, avertissement dans le journal." }
        ]
    }));
    println!("question : {q}");

    // 5. Une intention qui vient d'arriver : le manager ne l'a pas encore lue.
    call(&e, &h, INTENT_SUBMIT, json!({ "text": "Documente l'architecture du moteur de rendu dans docs/architecture.md" }));

    // Ce que les agents ont consommé, et la semaine Claude qui monte : Atlas Editor
    // en tire ce que vaut 1 % (1 M de jetons de Sonnet ici). I-1 a passé son
    // plafond, I-2 en approche.
    let now = zyvro_engine::engine::now_ms();
    let week = |percent: u8, at: u64| EventKind::UsageObserved { limit: zyvro_core::cost::UsageLimit {
        provider: zyvro_core::cost::Provider::Claude, window: "seven_day".into(), percent,
        resets_at: Some(now + 3 * 86_400_000), status: "allowed".into(), observed_at: at,
    } };
    let run = |intent: &str, role: zyvro_core::cost::RunRole, provider: zyvro_core::cost::Provider, input: u64, at: u64| EventKind::RunRecorded { run: zyvro_core::cost::Run {
        provider, role, agent: "démo".into(), task: None, intent: Some(intent.into()),
        model: Some(if provider == zyvro_core::cost::Provider::Claude { "claude-sonnet-5-5".into() } else { "gpt-6".into() }),
        effort: None, started_at: at - 60_000, ended_at: at,
        tokens: zyvro_core::cost::Tokens { input, ..Default::default() }, cost_cents: None, turns: Some(12),
        outcome: zyvro_core::cost::RunOutcome::Done,
    } };
    use zyvro_core::cost::{Provider::{Claude, Codex}, RunRole::{Manager, Session}};
    e.record(vec![
        week(20, now - 7_200_000),
        run("I-1", Session, Claude, 10_500_000, now - 6_000_000),
        run("I-1", Manager, Codex, 180_000, now - 5_900_000),
        run("I-2", Session, Claude, 8_500_000, now - 5_000_000),
        run("I-2", Manager, Codex, 90_000, now - 4_900_000),
        run("I-4", Session, Claude, 1_000_000, now - 4_000_000),
        week(40, now - 3_600_000),
        EventKind::IntentBudgetReached { intent: "I-1".parse().unwrap(), percent: 10.5 },
    ]).expect("consommation");

    // Le manager a lu ses fils (sauf la dernière intention, qui vient d'arriver).
    let read: Vec<_> = e.read(|s| {
        s.intents.values().filter(|i| i.id.to_string() != "I-5").map(|i| EventKind::IntentRead { intent: i.id, upto: i.messages.len() }).collect()
    });
    e.record(read).expect("lecture des fils");

    // Ce qu'Atlas Editor demanderait lui-même : le plan à lancer, la livraison à valider.
    for ask in e.read(zyvro_engine::orchestrator::pending_asks) {
        println!("demande d’Atlas Editor : {}", call(&e, &sys, ASK_HUMAN, ask));
    }

    // Savoir.
    for (kind, title, body) in [
        ("convention", "Les tests vivent à côté du code", "Chaque module a son `mod tests` ; pas de dossier tests/ sauf pour l'intégration."),
        ("decision", "Budget mémoire des textures : 512 Mo", "Choisi pour tenir sur les cartes 4 Go avec le reste du rendu."),
    ] {
        let r = e.call(&h, KNOWLEDGE_RECORD, json!({ "kind": kind, "title": title, "body": body, "tags": ["rendu"] }));
        println!("savoir : {r:?}");
    }
    println!("prêt : {}", root.display());
}

fn tasks_of(e: &Engine, intent: &str) -> Vec<String> {
    e.read(|s| s.intents.values().find(|i| i.id.to_string() == intent).map(|i| i.tasks.iter().map(ToString::to_string).collect()).unwrap_or_default())
}

/// Une vraie fusion dans le dépôt, pour que la revue de la tâche montre un diff.
fn merge_demo(root: &Path, task: &str, title: &str) {
    let branch = format!("zyvro/{task}");
    git(root, &["checkout", "-q", "-b", &branch]);
    std::fs::write(
        root.join("src/textures/cache.rs"),
        "//! Un cache LRU borné en octets.\n\nuse std::collections::HashMap;\n\npub struct TextureCache {\n    budget: usize,\n    used: usize,\n    entries: HashMap<String, (u64, Vec<u8>)>,\n    clock: u64,\n}\n\nimpl TextureCache {\n    pub fn new(budget: usize) -> Self {\n        Self { budget, used: 0, entries: HashMap::new(), clock: 0 }\n    }\n\n    pub fn get_or_load(&mut self, path: &str, load: impl FnOnce(&str) -> Vec<u8>) -> &[u8] {\n        self.clock += 1;\n        if !self.entries.contains_key(path) {\n            let bytes = load(path);\n            self.used += bytes.len();\n            self.entries.insert(path.to_owned(), (self.clock, bytes));\n            self.evict();\n        }\n        let entry = self.entries.get_mut(path).expect(\"présent\");\n        entry.0 = self.clock;\n        &entry.1\n    }\n\n    fn evict(&mut self) {\n        while self.used > self.budget {\n            let Some(oldest) = self.entries.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| k.clone()) else { break };\n            if let Some((_, bytes)) = self.entries.remove(&oldest) {\n                self.used -= bytes.len();\n            }\n        }\n    }\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/textures/mod.rs"),
        "mod cache;\n\npub use cache::TextureCache;\n\n/// Lit une texture sur le disque ; vide si elle manque.\npub fn load(path: &str) -> Vec<u8> {\n    std::fs::read(path).unwrap_or_default()\n}\n",
    )
    .unwrap();
    std::fs::write(root.join("README.md"), "# Démo\n\nUn petit moteur de rendu pour regarder Atlas Editor.\n\nLes textures passent par un cache LRU borné en mémoire.\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", &format!("{title} ({task})")]);
    git(root, &["checkout", "-q", "main"]);
    git(root, &["merge", "-q", "--no-ff", &branch, "-m", &format!("Fusionne {task} : {title}")]);
    git(root, &["branch", "-q", "-d", &branch]);
}
