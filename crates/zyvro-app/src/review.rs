//! La revue d'une tâche : ce que la session a fait, ses changements, et la
//! décision — approuver (Atlas Editor fusionne) ou demander des changements (la
//! session reprend avec ton retour).
//!
//! Trois étages : l'en-tête, épinglé en haut ; le contenu qui défile
//! (sections repliables, puis les changements fichier par fichier) ; la
//! décision et la note, épinglées en bas et toujours visibles.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, ElementId, Entity, Focusable, FontWeight, HighlightStyle, ScrollHandle, SharedString, StyledText, Subscription, Window, div,
    relative,
};
use serde_json::json;
use zyvro_core::IconName;
use zyvro_core::checks::{CheckRun, CheckStatus};
use zyvro_core::decision::{Decision, DecisionKind};
use zyvro_core::diff::{DiffStats, FileDiff, LineKind};
use zyvro_core::ids::{DecisionId, TaskId};
use zyvro_core::review::{AgentReview, Severity, Verdict};
use zyvro_core::tools;
use zyvro_core::work::{Flag, GateKind, GateState, Stage, Task};
use zyvro_core::Actor;
use zyvro_engine::{AgentInfo, AgentKind, git};

use crate::actions as act;
use crate::progress::{clock, trail, worker_mark};
use crate::theme::{self, Identity, Tone, leading, radius, size, sp, text, u};
use crate::ui::{self, ButtonKind};
use crate::workspace::{View, Workspace};

/// Au-delà, les changements sont tronqués à l'écran (ils restent entiers dans
/// Git) ; un fichier non affiché s'ouvre d'un clic.
const MAX_LINES: usize = 1200;

/// Hauteur d'une ligne de code : le rythme du diff (20 px, l'échelle `sp::S8`).
const LINE_H: f32 = sp::S8;

/// Largeur maximale de l’étiquette « Renommé depuis … » d’un fichier : le
/// chemin garde la place. Hors échelle : une largeur de texte.
const BADGE_MAX_W: f32 = 220.;

/// Largeur d'un chiffre en chasse fixe à 12 px : la gouttière se cale sur le
/// plus grand numéro du fichier. Hors échelle : c'est une largeur de glyphe.
const DIGIT_W: f32 = 7.5;

/// Le groupe de survol d'un en-tête de fichier : ses gestes (copier, ouvrir) y apparaissent.
const FILE_HEAD: &str = "diff-file-head";

/// La colonne des réponses d'une carte « Ton tour », au moins (comme dans le
/// fil) ; elle s'élargit pour un libellé long.
const DECISION_ACTIONS_W: f32 = 176.;
/// En deçà, les réponses passent sous la question.
const DECISION_TEXT_MIN: f32 = 220.;

pub(crate) enum ReviewDiff {
    Loading,
    Ready(Arc<DiffView>),
    Failed(String),
}

/// Les sections repliables de la revue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Summary,
    Choice,
    Report,
    Checks,
    Review,
}

/// Autant que de sections : leur état ouvert ou fermé se range à leur place.
const SECTIONS: usize = Section::Review as usize + 1;

pub(crate) struct Review {
    pub(crate) task: TaskId,
    diff: ReviewDiff,
    note: Option<(Entity<TextareaState>, Subscription)>,
    /// Le compte rendu complet est déplié.
    full_report: bool,
    /// Le défilement du contenu : la liste des fichiers y saute.
    scroll: ScrollHandle,
    /// Sections ouvertes ou fermées à la main (sinon leur état par défaut).
    sections: [Option<bool>; SECTIONS],
    /// Fichiers repliés à la main.
    collapsed: HashSet<usize>,
    /// Fichiers affichés en entier malgré la limite.
    forced: HashSet<usize>,
    /// Le fichier courant (J/K, ↓/↑ pour en changer, O pour le replier).
    current: Option<usize>,
    /// La place du premier fichier dans le contenu qui défile (pour y sauter).
    first_file: usize,
}

impl Review {
    /// Un retour est en cours d'écriture.
    pub(crate) fn writing(&self) -> bool {
        self.note.is_some()
    }

    pub(crate) fn note_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.note.as_ref().is_some_and(|(input, _)| input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn section_open(&self, s: Section, default: bool) -> bool {
        self.sections[s as usize].unwrap_or(default)
    }
}

// ---------------------------------------------------------------------------
// Le modèle du diff, prêt à l'affichage
// ---------------------------------------------------------------------------

/// Les changements d'une tâche, préparés une fois (hors du thread de
/// l'interface) : chemins découpés, libellés de blocs, surlignage au mot.
pub(crate) struct DiffView {
    files: Vec<FileView>,
    stats: DiffStats,
    /// Le commit de fusion, quand les changements viennent de là (branche supprimée).
    merge: Option<String>,
}

struct FileView {
    /// Le dossier, barre finale comprise (vide à la racine), et le nom.
    dir: SharedString,
    name: SharedString,
    renamed_from: Option<String>,
    created: bool,
    deleted: bool,
    binary: bool,
    added: u32,
    removed: u32,
    hunks: Vec<HunkView>,
    /// Lignes à l'écran, en-têtes de bloc compris.
    rows: usize,
    /// Chiffres du plus grand numéro de ligne : la largeur de la gouttière.
    digits: usize,
}

struct HunkView {
    label: SharedString,
    context: Option<SharedString>,
    lines: Vec<LineView>,
}

struct LineView {
    kind: LineKind,
    old: Option<u32>,
    new: Option<u32>,
    text: SharedString,
    /// Ce qui change vraiment dans la ligne (octets), face à sa paire.
    strong: Option<Range<usize>>,
}

impl DiffView {
    fn build(files: Vec<FileDiff>, merge: Option<String>) -> Self {
        let stats = DiffStats::of(&files);
        let files = files.into_iter().map(FileView::build).collect();
        Self { files, stats, merge }
    }
}

impl FileView {
    fn build(f: FileDiff) -> Self {
        let (dir, name) = match f.path.rsplit_once('/') {
            Some((dir, name)) => (format!("{dir}/"), name.to_owned()),
            None => (String::new(), f.path.clone()),
        };
        let mut max_no = 0;
        let hunks: Vec<HunkView> = f
            .hunks
            .into_iter()
            .map(|h| {
                let (label, context) = hunk_label(&h.header);
                let texts: Vec<String> = h.lines.iter().map(|l| l.text.replace('\t', "    ")).collect();
                let strong = pair_ranges(&h.lines.iter().map(|l| l.kind).zip(texts.iter().map(String::as_str)).collect::<Vec<_>>());
                let lines = h
                    .lines
                    .into_iter()
                    .zip(texts)
                    .zip(strong)
                    .map(|((l, text), strong)| {
                        max_no = max_no.max(l.old.unwrap_or(0)).max(l.new.unwrap_or(0));
                        LineView { kind: l.kind, old: l.old, new: l.new, text: text.into(), strong }
                    })
                    .collect();
                HunkView { label: label.into(), context: context.map(Into::into), lines }
            })
            .collect();
        let rows = hunks.iter().map(|h| h.lines.len() + 1).sum();
        Self {
            dir: dir.into(),
            name: name.into(),
            renamed_from: f.renamed_from,
            created: f.created,
            deleted: f.deleted,
            binary: f.binary,
            added: f.added,
            removed: f.removed,
            hunks,
            rows,
            digits: max_no.to_string().len().max(2),
        }
    }
}

/// L'en-tête d'un bloc, lisible : « @@ -118,7 +120,29 @@ fn render » donne
/// (« Lignes 120–148 », « fn render »). Un bloc qui ne fait que retirer est
/// situé dans l'ancienne version. Un en-tête illisible est rendu tel quel.
pub(crate) fn hunk_label(header: &str) -> (String, Option<String>) {
    let Some(rest) = header.strip_prefix("@@") else { return (header.to_owned(), None) };
    let (ranges, context) = rest.split_once("@@").unwrap_or((rest, ""));
    let parse = |s: &str| -> Option<(u32, u32)> {
        let mut it = s.splitn(2, ',');
        let start = it.next()?.parse().ok()?;
        let count = match it.next() {
            Some(c) => c.parse().ok()?,
            None => 1,
        };
        Some((start, count))
    };
    let (mut old, mut new) = (None, None);
    for part in ranges.split_whitespace() {
        if let Some(p) = part.strip_prefix('-') {
            old = parse(p);
        } else if let Some(p) = part.strip_prefix('+') {
            new = parse(p);
        }
    }
    let span = |(start, count): (u32, u32)| match count {
        0 | 1 => format!("Ligne {start}"),
        n => format!("Lignes {start}–{}", start + n - 1),
    };
    let label = match (old, new) {
        (Some(o), Some((_, 0))) => format!("{} {}", span(o), if o.1 > 1 { "supprimées" } else { "supprimée" }),
        (_, Some(n)) => span(n),
        _ => return (header.to_owned(), None),
    };
    let context = context.trim();
    (label, (!context.is_empty()).then(|| context.to_owned()))
}

/// Ce qui change vraiment entre une ligne retirée et la ligne ajoutée qui la
/// remplace : on ôte le préfixe et le suffixe communs, élargis au mot entier
/// pour ne pas couper un identifiant. Renvoie les plages (en octets) dans
/// l'ancienne et la nouvelle ligne ; `None` quand elles n'ont rien de commun
/// qui vaille d'être distingué (la ligne entière change).
pub(crate) fn word_diff(old: &str, new: &str) -> Option<(Range<usize>, Range<usize>)> {
    if old == new {
        return None;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    // Au milieu d'un mot : un caractère de mot de chaque côté de `at`.
    let mid_word = |s: &str, at: usize| s[..at].chars().next_back().is_some_and(is_word) && s[at..].chars().next().is_some_and(is_word);

    let mut prefix = 0;
    for (a, b) in old.chars().zip(new.chars()) {
        if a != b {
            break;
        }
        prefix += a.len_utf8();
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = 0;
    for (a, b) in old[prefix..].chars().rev().zip(new[prefix..].chars().rev()) {
        if a != b || suffix + a.len_utf8() > room {
            break;
        }
        suffix += a.len_utf8();
    }
    while prefix > 0 && (mid_word(old, prefix) || mid_word(new, prefix)) {
        prefix -= old[..prefix].chars().next_back().map_or(1, char::len_utf8);
    }
    while suffix > 0 && (mid_word(old, old.len() - suffix) || mid_word(new, new.len() - suffix)) {
        suffix -= old[old.len() - suffix..].chars().next().map_or(1, char::len_utf8);
    }
    let shared = format!("{}{}", &old[..prefix], &old[old.len() - suffix..]);
    if shared.trim().is_empty() {
        return None;
    }
    Some((prefix..old.len() - suffix, prefix..new.len() - suffix))
}

/// Le surlignage au mot d'un bloc : dans chaque suite de lignes retirées
/// suivie de lignes ajoutées, la i-ième retirée fait paire avec la i-ième ajoutée.
pub(crate) fn pair_ranges(lines: &[(LineKind, &str)]) -> Vec<Option<Range<usize>>> {
    let mut out = vec![None; lines.len()];
    let mut i = 0;
    while i < lines.len() {
        if lines[i].0 != LineKind::Removed {
            i += 1;
            continue;
        }
        let removed = i;
        while i < lines.len() && lines[i].0 == LineKind::Removed {
            i += 1;
        }
        let added = i;
        while i < lines.len() && lines[i].0 == LineKind::Added {
            i += 1;
        }
        for k in 0..(added - removed).min(i - added) {
            if let Some((o, n)) = word_diff(lines[removed + k].1, lines[added + k].1) {
                out[removed + k] = Some(o);
                out[added + k] = Some(n);
            }
        }
    }
    out
}

/// La décision ouverte qui porte sur cette tâche (revue ou fusion).
fn open_decision(engine: &zyvro_engine::Engine, task: TaskId) -> Option<Decision> {
    engine.read(|s| {
        s.open_decisions()
            .find(|d| d.task == Some(task) && matches!(d.kind, DecisionKind::Review | DecisionKind::Merge))
            .cloned()
    })
}

// ---------------------------------------------------------------------------
// État et actions
// ---------------------------------------------------------------------------

impl Workspace {
    /// Changer le modèle ou l'effort de la session d'une tâche.
    fn set_task_choice(&mut self, task: TaskId, mut input: serde_json::Value, cx: &mut Context<Self>) {
        input["task"] = json!(task);
        match self.engine.call(&Actor::Human, tools::TASK_UPDATE, input) {
            Ok(_) => self.notify("Choix enregistré", "La prochaine session de la tâche le prendra.", cx),
            Err(e) => self.notify("Refusé", &e.to_string(), cx),
        }
    }

    /// Clore une tâche sans rien fusionner : déjà faite, ou devenue sans objet.
    /// Arrête une tâche tout de suite : sa session ou sa relecture s'arrête, elle attend « Relancer ».
    pub(crate) fn stop_task(&mut self, task: TaskId, cx: &mut Context<Self>) {
        match self.agents.stop_task(task) {
            Ok(()) => self.notify_success(&format!("{task} arrêtée"), "Elle ne repart pas seule ; « Relancer » la reprend, avec ce qui est déjà fait.", cx),
            Err(e) => self.notify_error("Arrêt impossible", &e, cx),
        }
        cx.notify();
    }

    /// Relance une tâche arrêtée ou en échec, dans une conversation neuve.
    pub(crate) fn retry_task(&mut self, task: TaskId, cx: &mut Context<Self>) {
        match self.agents.retry_task(task) {
            Ok(()) => self.notify_success(&format!("{task} relancée"), "Elle repart dès qu’une session est libre ; son emplacement garde ce qui est déjà fait.", cx),
            Err(e) => self.notify_error("Relance impossible", &e, cx),
        }
        cx.notify();
    }

    fn close_task(&mut self, task: TaskId, cx: &mut Context<Self>) {
        match self.engine.call(&Actor::Human, tools::TASK_UPDATE, json!({ "task": task, "close": "Close par toi : rien à fusionner" })) {
            Ok(_) => self.notify("Tâche close", "Elle ne retient plus la livraison de son intention.", cx),
            Err(e) => self.notify("Refusé", &e.to_string(), cx),
        }
    }

    pub(crate) fn open_review(&mut self, task: TaskId, with_note: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stash_review_note(cx);
        self.review = Some(Review {
            task,
            diff: ReviewDiff::Loading,
            note: None,
            full_report: false,
            scroll: ScrollHandle::new(),
            sections: [None; SECTIONS],
            collapsed: HashSet::new(),
            forced: HashSet::new(),
            current: None,
            first_file: 0,
        });
        self.load_diff(task, cx);
        if with_note {
            self.open_note(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stash_review_note(cx);
        if self.review.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Le diff se calcule (et se prépare à l'affichage) hors du thread de l'interface.
    fn load_diff(&mut self, task: TaskId, cx: &mut Context<Self>) {
        let root = self.engine.root().to_path_buf();
        cx.spawn(async move |this, cx| {
            // Sa branche, sinon (fusionnée, branche supprimée) ce que sa fusion a apporté.
            let diff = cx
                .background_executor()
                .spawn(async move {
                    git::task_diff(&root, task)
                        .map(|files| (files, None))
                        .or_else(|e| git::merged_task_diff(&root, task).map(|(sha, files)| (files, Some(sha))).map_err(|_| e))
                        .map(|(files, merge)| DiffView::build(files, merge))
                })
                .await;
            this.update(cx, |ws, cx| {
                if let Some(review) = ws.review.as_mut().filter(|r| r.task == task) {
                    review.diff = match diff {
                        Ok(view) => ReviewDiff::Ready(Arc::new(view)),
                        Err(e) => ReviewDiff::Failed(e),
                    };
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// La note de revue en cours d'écriture est gardée pour sa tâche : refermer la revue ne la perd pas.
    pub(crate) fn stash_review_note(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_ref() else { return };
        let Some((input, _)) = &review.note else { return };
        let text = input.read(cx).value().to_string();
        if text.trim().is_empty() {
            self.review_notes.remove(&review.task);
        } else {
            self.review_notes.insert(review.task, text);
        }
    }

    fn open_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.review.as_ref().and_then(|r| self.review_notes.get(&r.task).cloned()).unwrap_or_default();
        let Some(review) = self.review.as_mut() else { return };
        if review.note.is_none() {
            let len = draft.len();
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 10)
                    .submit_on_enter(true)
                    .placeholder("Ce qu’il faut changer, et pourquoi. La session reprendra avec ce retour.")
                    .default_value(draft)
            });
            input.update(cx, |i, cx| i.set_selected_range(len..len, cx));
            // Entrée renvoie, comme le champ du fil ; Maj+Entrée va à la ligne.
            let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    this.send_changes(window, cx);
                }
            });
            review.note = Some((input, subscription));
        }
        if let Some((input, _)) = &review.note {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn close_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stash_review_note(cx);
        if let Some(review) = self.review.as_mut() {
            review.note = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn send_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_ref() else { return };
        let task = review.task;
        let note = review.note.as_ref().map(|(input, _)| input.read(cx).value().trim().to_owned()).unwrap_or_default();
        if note.is_empty() {
            self.notify("Un mot pour la session", "Dis ce qu’il faut changer : la session reprendra avec ce retour.", cx);
            return;
        }
        let Some(decision) = open_decision(&self.engine, task).filter(|d| d.kind == DecisionKind::Review) else {
            self.notify("Plus de revue ouverte", &format!("{task} n’attend plus de revue."), cx);
            return;
        };
        self.resolve_with_note(decision.id, &format!("changes/{task}"), Some(note), cx);
        self.review_notes.remove(&task);
        if let Some(review) = self.review.as_mut() {
            review.note = None;
        }
        // Le champ disparaît : le clavier revient à la fenêtre.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Répond à une décision. « Demander des changements » ouvre la revue
    /// avec la note : un retour sans explication n'aide pas la session.
    pub(crate) fn answer(&mut self, decision: DecisionId, answer: &str, task: Option<TaskId>, window: &mut Window, cx: &mut Context<Self>) {
        // Abandonner, annuler des fusions : on ne revient pas dessus, on demande d'abord.
        if zyvro_core::decision::irreversible(answer) {
            self.confirm_answer = Some(crate::workspace::PendingAnswer { decision, answer: answer.to_owned(), task });
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        match (answer.split_once('/'), task) {
            (Some(("changes", _)), Some(task)) => {
                if self.review.as_ref().is_some_and(|r| r.task == task) {
                    self.open_note(window, cx);
                } else {
                    self.open_review(task, true, window, cx);
                }
            }
            _ => {
                self.resolve(decision, answer, cx);
                // Approuvée depuis sa revue : la revue suivante qui t'attend s'ouvre.
                if let (Some(("approve", _)), Some(task)) = (answer.split_once('/'), task)
                    && self.review.as_ref().is_some_and(|r| r.task == task)
                {
                    self.open_next_review(task, window, cx);
                }
            }
        }
    }

    /// La prochaine revue ouverte du projet, après `done` ; sinon la revue se ferme.
    fn open_next_review(&mut self, done: TaskId, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.engine.read(|s| {
            s.open_decisions().filter(|d| d.kind == DecisionKind::Review).filter_map(|d| d.task).find(|t| *t != done).map(|t| (t, s.tasks.get(&t).map(|t| t.intent)))
        });
        match next {
            Some((task, intent)) => {
                if let Some(intent) = intent
                    && self.view != View::Intent(intent)
                {
                    self.select_intent(intent, window, cx);
                }
                self.open_review(task, false, window, cx);
                self.notify("Revue suivante", &format!("{task} attend aussi ta revue."), cx);
            }
            None => self.close_review(window, cx),
        }
    }

    /// La réponse confirmée part.
    pub(crate) fn confirm_pending_answer(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pending) = self.confirm_answer.take() {
            self.resolve(pending.decision, &pending.answer, cx);
        }
        cx.notify();
    }

    pub(crate) fn resolve_with_note(&mut self, decision: DecisionId, answer: &str, note: Option<String>, cx: &mut Context<Self>) {
        let result = self.engine.call(
            &Actor::Human,
            tools::DECISION_RESOLVE,
            json!({ "decision": decision, "answer": answer, "note": note }),
        );
        match result {
            Ok(out) => {
                let label = out["label"].as_str().unwrap_or(answer).to_owned();
                self.notify_success("Réponse enregistrée", &format!("« {label} »."), cx);
            }
            Err(e) => self.notify("Réponse refusée", &e.to_string(), cx),
        }
    }

    /// Touches de l'écran de revue : les raccourcis de la décision ouverte,
    /// Échap pour revenir. Rien quand on tape dans la note.
    pub(crate) fn review_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(review) = self.review.as_ref() else { return false };
        if review.note_focused(window, cx) {
            return false;
        }
        let task = review.task;
        let decision = open_decision(&self.engine, task);
        let hit = decision.as_ref().and_then(|d| {
            d.actions.iter().find(|a| a.key.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(key))).map(|a| (d.id, a.id.clone()))
        });
        if let Some((decision, answer)) = hit {
            self.answer(decision, &answer, Some(task), window, cx);
            return true;
        }
        // Parcourir les changements au clavier.
        match key {
            "j" | "down" => self.step_file(1, cx),
            "k" | "up" => self.step_file(-1, cx),
            "o" => self.toggle_current_file(cx),
            _ => false,
        }
    }

    /// Le nombre de fichiers du diff affiché (0 tant qu'il se calcule).
    fn diff_files(&self) -> usize {
        match self.review.as_ref().map(|r| &r.diff) {
            Some(ReviewDiff::Ready(view)) => view.files.len(),
            _ => 0,
        }
    }

    /// Passe au fichier suivant (`delta` 1) ou précédent (-1), et y saute.
    fn step_file(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let count = self.diff_files();
        let Some(r) = self.review.as_mut() else { return false };
        if count == 0 {
            return false;
        }
        let next = match r.current {
            Some(i) => (i as isize + delta).clamp(0, count as isize - 1) as usize,
            None if delta > 0 => 0,
            None => count - 1,
        };
        r.current = Some(next);
        let item = r.first_file + next;
        self.jump_to_file(next, item, cx);
        true
    }

    /// Replie ou déplie le fichier courant (le premier, si aucun).
    fn toggle_current_file(&mut self, cx: &mut Context<Self>) -> bool {
        if self.diff_files() == 0 {
            return false;
        }
        let Some(r) = self.review.as_mut() else { return false };
        let index = *r.current.get_or_insert(0);
        self.toggle_file(index, cx);
        true
    }

    /// Le chemin d'un fichier du diff, tel que Git le donne (relatif au projet).
    fn file_path(&self, index: usize) -> Option<String> {
        match self.review.as_ref().map(|r| &r.diff) {
            Some(ReviewDiff::Ready(view)) => view.files.get(index).map(|f| format!("{}{}", f.dir, f.name)),
            _ => None,
        }
    }

    fn copy_file_path(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.file_path(index) {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path.clone()));
            self.notify_success("Chemin copié", &path, cx);
        }
    }

    /// Le fichier sur le disque : celui du dossier de travail de la tâche s'il
    /// existe encore, sinon celui du projet.
    fn file_on_disk(&self, index: usize) -> Option<(String, std::path::PathBuf)> {
        let (path, task) = (self.file_path(index)?, self.review.as_ref()?.task);
        let root = self.engine.root().to_path_buf();
        let place = git::task_dir(&root, task).map(|d| d.join(&path)).filter(|p| p.exists()).unwrap_or_else(|| root.join(&path));
        Some((path, place))
    }

    /// Ouvre le fichier avec l'application par défaut.
    fn open_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((path, place)) = self.file_on_disk(index) else { return };
        if place.exists() {
            cx.open_with_system(&place);
        } else {
            self.notify("Fichier introuvable", &format!("{path} n’existe pas (ou plus) dans le projet."), cx);
        }
    }

    /// Montre le fichier dans son dossier (Explorateur, Finder).
    fn reveal_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((path, place)) = self.file_on_disk(index) else { return };
        if place.exists() {
            cx.reveal_path(&place);
        } else {
            self.notify("Fichier introuvable", &format!("{path} n’existe pas (ou plus) dans le projet."), cx);
        }
    }

    /// Ouvre la revue d'une tâche à côté du fil ; un second clic sur la même
    /// tâche (ou Échap) la referme.
    pub(crate) fn go_review(&mut self, task: TaskId, window: &mut Window, cx: &mut Context<Self>) {
        if self.review.as_ref().is_some_and(|r| r.task == task && !r.writing()) {
            self.close_review(window, cx);
        } else {
            self.open_review(task, false, window, cx);
        }
    }

    fn toggle_section(&mut self, s: Section, open: bool, cx: &mut Context<Self>) {
        if let Some(r) = self.review.as_mut() {
            r.sections[s as usize] = Some(!open);
            cx.notify();
        }
    }

    fn toggle_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(r) = self.review.as_mut() {
            if !r.collapsed.remove(&index) {
                r.collapsed.insert(index);
            }
            r.current = Some(index);
            cx.notify();
        }
    }

    fn show_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(r) = self.review.as_mut() {
            r.forced.insert(index);
            r.collapsed.remove(&index);
            cx.notify();
        }
    }

    /// Saute au fichier `index`, rangé à la position `item` dans le contenu.
    fn jump_to_file(&mut self, index: usize, item: usize, cx: &mut Context<Self>) {
        if let Some(r) = self.review.as_mut() {
            r.collapsed.remove(&index);
            r.current = Some(index);
            r.scroll.scroll_to_top_of_item(item);
            cx.notify();
        }
    }
}

// ---------------------------------------------------------------------------
// Rendu
// ---------------------------------------------------------------------------

impl Workspace {
    /// La revue ; `panel` : dans le panneau à droite du fil, plus serrée.
    pub(crate) fn render_review(&mut self, panel: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(review) = self.review.as_ref() else { return div().into_any_element() };
        let task_id = review.task;
        // `read` : l'état du moteur, ou celui d'une intention archivée relue du journal.
        let reviews: Vec<AgentReview> = self.read(|s| s.reviews.get(&task_id).cloned().unwrap_or_default());
        let check_run: Option<CheckRun> = self.read(|s| s.check_runs.get(&task_id).and_then(|v| v.last()).cloned());
        let Some((task, flag)) = self.read(|s| s.tasks.get(&task_id).map(|t| (t.clone(), s.effective_flag(t)))) else {
            return ui::empty_state(IconName::Alert, None, "Tâche introuvable", "Elle n’existe pas dans ce projet.").into_any_element();
        };
        let decision = open_decision(&self.engine, task_id);
        let note = review.note.as_ref().map(|(input, _)| input.clone());
        let note_focused = review.note_focused(window, cx);
        let live = self.live_agents().into_iter().find(|a| a.kind != AgentKind::Manager && a.target == task_id.to_string());
        let current = review.current;
        let now = zyvro_engine::engine::now_ms();
        let scroll = review.scroll.clone();
        let full_report = review.full_report;
        let collapsed = review.collapsed.clone();
        let forced = review.forced.clone();

        // Ouvertes d'office quand elles ont quelque chose d'important à dire.
        let checks_running = checks_running(&task);
        let checks_alarm = checks_running || check_run.as_ref().is_some_and(|r| !r.passed());
        let review_running = task.gates.get(GateKind::Review) == GateState::Running;
        let review_alarm = review_running || reviews.last().is_some_and(|r| r.verdict == Verdict::Changes);
        let open_summary = review.section_open(Section::Summary, true);
        // Ouverte tant qu'aucune session ne l'a prise : c'est le moment d'ajuster.
        let open_choice = review.section_open(Section::Choice, task.untouched());
        let choice = self.read(|s| zyvro_core::models::for_session(s, &task));
        let ceiling = self.read(|s| (s.policy.max_model, s.policy.max_effort));
        let editable = self.archived.as_ref().is_none_or(|(id, _)| *id != task.intent) && !task.done() && task.closed.is_none();
        let open_report = review.section_open(Section::Report, true);
        let open_checks = review.section_open(Section::Checks, checks_alarm);
        let open_reviews = review.section_open(Section::Review, review_alarm);
        let diff = match &review.diff {
            ReviewDiff::Loading => None,
            ReviewDiff::Ready(view) => Some(Ok(view.clone())),
            ReviewDiff::Failed(e) => Some(Err(e.clone())),
        };

        // Le contenu qui défile : une liste plate d'éléments, pour que la
        // liste des fichiers sache à quelle position sauter.
        let mut items: Vec<AnyElement> = Vec::new();
        if let Some(agent) = live.as_ref() {
            items.push(live_card(agent, now).into_any_element());
        }
        items.push(
            section(Section::Summary, "Résumé de la session", None, open_summary, cx)
                .when(open_summary, |c| c.child(section_body().child(summary(&task))))
                .into_any_element(),
        );
        items.push(
            section(Section::Choice, "Modèle et effort", Some(meta_text(choice.short()).into_any_element()), open_choice, cx)
                .when(open_choice, |c| c.child(section_body().child(choice_body(&task, &choice, ceiling, editable, cx))))
                .into_any_element(),
        );
        if let Some(report) = task.report.as_deref() {
            let lines = report.lines().count();
            items.push(
                section(Section::Report, "Rapport", Some(meta_text(ui::plural(lines, "ligne")).into_any_element()), open_report, cx)
                    .when(open_report, |c| c.child(section_body().child(report_body(report, full_report, cx))))
                    .into_any_element(),
            );
        }
        if check_run.is_some() || checks_running {
            let meta = checks_meta(check_run.as_ref(), checks_running);
            items.push(
                section(Section::Checks, "Vérifications", Some(meta), open_checks, cx)
                    .when(open_checks, |c| c.child(section_body().child(checks_body(check_run.as_ref(), checks_running))))
                    .into_any_element(),
            );
        }
        if !reviews.is_empty() || review_running {
            let meta = reviews_meta(&reviews, review_running);
            items.push(
                section(Section::Review, "Relecture", Some(meta), open_reviews, cx)
                    .when(open_reviews, |c| c.child(section_body().child(reviews_body(&reviews))))
                    .into_any_element(),
            );
        }
        match diff {
            _ if task.untouched() => {
                let blocker = self.agents.start_blocker();
                let why = match blocker {
                    _ if task.stage == Stage::Draft => "Elle est proposée : elle démarrera quand tu lanceras le plan.".to_owned(),
                    Some(b) if task.stage == Stage::Ready && self.engine.read(|s| crate::sidebar::idle_ready(s, &task)) => format!("Elle est prête, mais {}", b.long),
                    _ if task.stage == Stage::Ready => {
                        let short = blocker.as_ref().map(|b| b.short.clone());
                        format!("{}.", self.engine.read(|s| crate::now::ready_wait(s, &task, short.as_deref())))
                    }
                    _ => "Elle démarrera dès qu’une session et un dossier de travail seront libres.".to_owned(),
                };
                items.push(
                    ui::empty_state(IconName::Clock, None, "Pas encore commencée", &format!("Aucune session ne l’a prise : pas encore de changements. {why}"))
                        .into_any_element(),
                );
            }
            None => items.push(diff_loading().into_any_element()),
            Some(Err(_)) if task.stage == Stage::Merged => items.push(
                ui::card()
                    .px(u(sp::S7))
                    .py(u(sp::S6))
                    .text_size(u(text::SM))
                    .text_color(theme::text_secondary())
                    .child("Fusionnée : sa branche a été supprimée, son travail est dans la branche d’Atlas Editor.")
                    .into_any_element(),
            ),
            Some(Err(e)) => items.push(diff_error(&e).into_any_element()),
            Some(Ok(view)) => {
                let first_file = items.len() + 1;
                if let Some(r) = self.review.as_mut() {
                    r.first_file = first_file;
                }
                items.push(file_index(&view, first_file, current, cx).into_any_element());
                let mut budget = MAX_LINES;
                for (i, file) in view.files.iter().enumerate() {
                    let open = !collapsed.contains(&i);
                    let shown = if !open {
                        0
                    } else if forced.contains(&i) {
                        file.rows
                    } else {
                        let shown = budget.min(file.rows);
                        budget -= shown;
                        shown
                    };
                    items.push(file_card(i, file, open, shown, panel, current == Some(i), cx).into_any_element());
                }
            }
        }

        let content = div()
            .id("review-content")
            .flex()
            .flex_col()
            .gap(u(sp::S6))
            .px(u(if panel { sp::S8 } else { sp::S11 }))
            .pt(u(sp::S7))
            .pb(u(sp::S10))
            .when(!panel, |d| d.items_center())
            .children(items.into_iter().map(|item| div().flex_none().w_full().when(!panel, |d| d.max_w(u(size::SCREEN))).child(item)));

        // La décision, épinglée en bas dans une carte « Ton tour », avec la note.
        let footer = (decision.is_some() || note.is_some()).then(|| {
            div()
                .flex_none()
                .flex()
                .flex_col()
                .when(!panel, |d| d.items_center())
                .px(u(if panel { sp::S8 } else { sp::S11 }))
                .pt(u(sp::S4))
                .pb(u(sp::S7))
                .child(
                    ui::turn_card()
                        .w_full()
                        .when(!panel, |d| d.max_w(u(size::SCREEN)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(u(sp::S6))
                                .pl(u(sp::S8 - 2.))
                                .pr(u(sp::S7))
                                .pt(u(sp::S7 - 2.))
                                .pb(u(sp::S7))
                                .when_some(decision.as_ref(), |c, d| c.child(self.decision_bar(d, &task, now, cx)))
                                .when_some(note, |c, input| c.child(note_box(input, note_focused, cx))),
                        ),
                )
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header(&task, flag, live.as_ref(), panel, cx))
            .child(ui::scroll_y("review-scroll", &scroll, content))
            .children(footer)
            .into_any_element()
    }

    /// La décision « Ton tour » : quoi, qui le demande et depuis quand à
    /// gauche ; les réponses empilées à droite, la recommandée en bleu.
    fn decision_bar(&self, d: &Decision, task: &Task, now: u64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (icon, _) = ui::decision_style(d.kind);
        let id = d.id;
        let task_id = task.id;
        let kind = match d.kind {
            DecisionKind::Review => "Revue",
            DecisionKind::Merge => "Fusion",
            other => other.label(),
        };
        let recommended = d.actions.iter().any(|a| ButtonKind::from(a.variant) == ButtonKind::Primary);
        let left = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(u(DECISION_TEXT_MIN))
            .gap(u(sp::S5))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(u(sp::S5))
                    .child(ui::turn_eyebrow(icon, kind))
                    .child(ui::meta(format!("demandée par {} · {}", crate::decisions::resolver(&d.requested_by), ui::ago(d.created_at, now))).text_color(theme::text_disabled())),
            )
            .child(div().text_size(u(text::MD)).font_weight(FontWeight::SEMIBOLD).line_height(relative(leading::TIGHT)).text_color(theme::text_primary()).child(d.title.clone()))
            .when_some(d.body.clone().filter(|b| !b.is_empty() && d.kind == DecisionKind::Merge), |c, body| {
                c.child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).text_color(theme::text_secondary()).child(body))
            });
        let right = div()
            .flex()
            .flex_col()
            .flex_none()
            .min_w(u(DECISION_ACTIONS_W))
            .gap(u(sp::S4))
            .when(recommended, |c| {
                c.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(u(sp::S3))
                        .h(u(14.))
                        .text_size(u(text::XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::action_primary())
                        .child(div().size(u(sp::S3)).rounded_full().bg(theme::action_primary()))
                        .child("Recommandé"),
                )
            })
            .children(d.actions.iter().map(|a| {
                let answer = a.id.clone();
                let kind = ButtonKind::from(a.variant);
                ui::turn_button(SharedString::from(format!("review-{id}-{}", a.id)), a.label.clone(), kind, a.key.as_deref(), kind == ButtonKind::Primary)
                    .on_click(cx.listener(move |this, _, w, cx| this.answer(id, &answer, Some(task_id), w, cx)))
            }));
        div().flex().flex_wrap().items_start().gap_x(u(sp::S9)).gap_y(u(sp::S6)).child(left).child(right)
    }
}

/// Les vérifications du projet tournent sur cette tâche.
fn checks_running(task: &Task) -> bool {
    [GateKind::Build, GateKind::Tests, GateKind::Format].into_iter().any(|g| task.gates.get(g) == GateState::Running)
}

/// La légende des portes, en infobulle : B T F R H M.
fn gates_legend() -> String {
    GateKind::ALL
        .map(|g| {
            let name = match g {
                GateKind::Review => "relecture",
                g => g.label(),
            };
            format!("{} {}", g.letter(), name)
        })
        .join(" · ")
}

/// L'en-tête épinglé : id, titre, état, qui travaille ; puis rôle, voie,
/// budget, branche et portes.
fn header(task: &Task, flag: Option<Flag>, live: Option<&AgentInfo>, panel: bool, cx: &mut Context<Workspace>) -> Div {
    let close = if panel {
        ui::icon_button("review-close", IconName::Close, "Fermer la revue · Échap").on_click(cx.listener(|this, _, w, cx| this.close_review(w, cx)))
    } else {
        ui::button("review-close", "Retour", ButtonKind::Ghost, Some("Échap"), true).on_click(cx.listener(|this, _, w, cx| this.close_review(w, cx)))
    };
    let facts = [
        task.role.display().to_owned(),
        task.lane.display().to_owned(),
        format!("budget {}", task.budget_label()),
    ];
    div()
        .flex_none()
        .flex()
        .flex_col()
        .when(!panel, |d| d.items_center())
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .when(!panel, |d| d.max_w(u(size::SCREEN)))
                .px(u(if panel { sp::S8 } else { sp::S11 }))
                .pt(u(sp::S8))
                .pb(u(sp::S6))
                // « T-3 · Revue de la tâche », puis le bouton pour revenir.
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S3))
                        .text_size(u(text::XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_tertiary())
                        .child(ui::copy_id("review-id", task.id.to_string()))
                        .child(div().text_color(theme::text_disabled()).child("·"))
                        .child("Revue de la tâche")
                        .child(div().flex_1())
                        .child({
                            let id = task.id;
                            ui::icon_button("review-shell", IconName::Terminal, "Un shell sur sa branche, dans son emplacement de travail")
                                .on_click(cx.listener(move |this, _, w, cx| this.open_task_shell(id, w, cx)))
                        })
                        .child(close),
                )
                .child(
                    ui::display(task.title.clone(), text::DISPLAY)
                        .mt(u(sp::S2))
                        .line_height(relative(leading::TIGHT)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(u(sp::S4))
                        .mt(u(sp::S5))
                        .child(match &task.closed {
                            Some(_) => ui::pill("Close", None, true),
                            None => ui::pill(task.stage.label(), ui::stage_tone(task.stage), true),
                        })
                        .when_some(flag, |d, f| d.child(ui::pill(f.label(), Some(ui::flag_tone(f)), true)))
                        .children(worker_mark(task, live))
                        .child(div().flex_1())
                        .when(live.is_some() && !task.done(), |d| {
                            let id = task.id;
                            d.child(
                                ui::button_icon("review-stop-task", IconName::Pause, "Arrêter", ButtonKind::Secondary, true)
                                    .tooltip(ui::tooltip("Arrête sa session tout de suite ; « Relancer » la reprend, avec ce qui est déjà fait"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.stop_task(id, cx))),
                            )
                        })
                        .when(closable(task, flag), |d| {
                            let id = task.id;
                            d.child(
                                ui::button_icon("review-retry-task", IconName::Play, "Relancer", ButtonKind::Primary, true)
                                    .tooltip(ui::tooltip("Une conversation neuve ; son emplacement de travail garde ce qui est déjà fait"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.retry_task(id, cx))),
                            )
                            .child(
                                ui::button("review-close-task", "Clore : déjà faite", ButtonKind::Secondary, None, true)
                                    .tooltip(ui::tooltip("Rien à fusionner : la tâche est close et ne retient plus la livraison de l’intention"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.close_task(id, cx))),
                            )
                        })
                        .child(div().id("review-gates").child(ui::gates(&task.gates, true)).tooltip(ui::tooltip(gates_legend()))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S3))
                        .min_w_0()
                        .mt(u(sp::S4))
                        .text_size(u(text::XS))
                        .text_color(theme::text_tertiary())
                        .child(div().flex_none().child(facts.join(" · ")))
                        .child(div().flex_none().text_color(theme::text_disabled()).child("·"))
                        .child(ui::icon(IconName::Branch, 12., theme::text_disabled()))
                        .child(ui::copy_id("review-branch", git::task_branch(task.id)).min_w_0()),
                ),
        )
}

/// Une tâche arrêtée (échec, interruption) qu'on peut clore sans fusion :
/// souvent, une autre a déjà fait le travail.
fn closable(task: &Task, flag: Option<Flag>) -> bool {
    !task.done()
        && matches!(flag, Some(Flag::Failed | Flag::Interrupted))
        && !matches!(task.stage, Stage::Running | Stage::Verifying | Stage::Approved)
}

/// Une section repliable : en-tête cliquable, résumé à droite ; le corps est
/// ajouté par l'appelant quand elle est ouverte.
fn section(s: Section, title: &str, meta: Option<AnyElement>, open: bool, cx: &mut Context<Workspace>) -> Div {
    let id: ElementId = ("review-section", s as usize).into();
    ui::card().flex().flex_col().child(
        ui::disclosure(id, title.to_owned(), open)
            .when(open, |d| d.rounded_b(u(0.)))
            .child(div().flex_1())
            .children(meta)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(s, open, cx))),
    )
}

fn section_body() -> Div {
    div().flex().flex_col().gap(u(sp::S5)).px(u(sp::S7)).pt(u(sp::S2)).pb(u(sp::S7))
}

fn meta_text(t: impl Into<SharedString>) -> Div {
    div().flex_none().text_size(u(text::XS)).font_features(theme::tabular()).text_color(theme::text_tertiary()).child(t.into())
}

/// Un bloc libellé : petit titre au-dessus, texte en dessous.
fn labeled(title: &str, body: impl IntoElement) -> Div {
    div().flex().flex_col().gap(u(sp::S2)).child(ui::label(title)).child(body)
}

fn summary(task: &Task) -> Div {
    // Le compte rendu de la session quand elle en a rendu un ; la dernière
    // activité (souvent celle d'Atlas Editor : vérifiée, fusionnée…) dit où en est la tâche.
    let report = task.summary.clone().or_else(|| task.activity.clone());
    let status = task.activity.clone().filter(|a| task.summary.as_ref().is_some_and(|s| s != a));
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S6))
        .when_some(report, |c, report| {
            c.child(labeled("Ce que dit la session", div().text_size(u(text::BASE)).line_height(relative(leading::RELAXED)).child(report)))
        })
        .when_some(status, |c, status| {
            c.child(labeled(
                "Où elle en est",
                div().text_size(u(text::SM)).line_height(relative(leading::RELAXED)).text_color(theme::text_secondary()).child(status),
            ))
        })
        .child(labeled(
            "Consigne du manager",
            div().text_size(u(text::SM)).line_height(relative(leading::RELAXED)).text_color(theme::text_secondary()).child(task.brief.clone()),
        ))
}

/// Le modèle et l'effort de la session : le choix du manager, pourquoi, et
/// de quoi le changer (au prochain lancement de la session).
fn choice_body(
    task: &Task,
    choice: &zyvro_core::models::Choice,
    (max_model, max_effort): (zyvro_core::models::ModelTier, zyvro_core::models::Effort),
    editable: bool,
    cx: &mut Context<Workspace>,
) -> Div {
    use zyvro_core::models::{DEFAULT_EFFORT, DEFAULT_MODEL, Effort, ModelTier};
    let id = task.id;
    let (model, effort) = (task.model.unwrap_or(DEFAULT_MODEL), task.effort.unwrap_or(DEFAULT_EFFORT));
    let models = ui::segmented(ModelTier::ALL.map(|m| {
        let seg = ui::segment(SharedString::from(format!("choice-model-{}", m.cli())), m.label(), model == m);
        let seg = if m > max_model { seg.opacity(0.45).tooltip(ui::tooltip("Au-dessus du plafond des réglages")) } else { seg };
        if editable && m != model {
            seg.on_click(cx.listener(move |this, _, _, cx| this.set_task_choice(id, json!({ "model": m }), cx)))
        } else {
            seg
        }
    }));
    let efforts = ui::segmented(Effort::ALL.map(|e| {
        let seg = ui::segment(SharedString::from(format!("choice-effort-{}", e.cli())), e.label(), effort == e);
        let seg = if e > max_effort { seg.opacity(0.45).tooltip(ui::tooltip("Au-dessus du plafond des réglages")) } else { seg };
        if editable && e != effort {
            seg.on_click(cx.listener(move |this, _, _, cx| this.set_task_choice(id, json!({ "effort": e }), cx)))
        } else {
            seg
        }
    }));
    let why = match &task.choice_why {
        Some(why) => why.clone(),
        None if task.model.is_none() && task.effort.is_none() => "Le plan n’a rien précisé : Atlas Editor prend le choix par défaut.".to_owned(),
        None => "Choisi par le manager.".to_owned(),
    };
    let mut notes = choice.adjustments();
    if !notes.is_empty() {
        notes.insert(0, format!("La prochaine session prendra {}", choice.label()));
    }
    let row = |title: &str, control: Div| div().flex().items_center().justify_between().gap(u(sp::S6)).child(ui::label(title)).child(control);
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S5))
        .child(row("Modèle", models))
        .child(row("Effort", efforts))
        .child(labeled("Pourquoi", div().text_size(u(text::SM)).line_height(relative(leading::RELAXED)).text_color(theme::text_secondary()).child(why)))
        .when(!notes.is_empty(), |c| c.child(div().text_size(u(text::SM)).text_color(Tone::Attention.text()).child(notes.join(" ; "))))
        .child(meta_text(if editable {
            "Un changement vaut au prochain lancement de sa session. Le plafond se règle dans les Réglages."
        } else {
            "La tâche est finie : son choix ne se change plus."
        }))
}

/// Ce que fait l'agent sur cette tâche, en direct : ses dernières étapes.
fn live_card(agent: &AgentInfo, now: u64) -> Div {
    let (who, name) = match agent.kind {
        AgentKind::Reviewer => (Identity::of(agent.provider), format!("Relecture {}", agent.provider.label())),
        _ => (Identity::Claude, "Session Claude".to_owned()),
    };
    let tone = if agent.kind == AgentKind::Reviewer { Tone::Review } else { Tone::Running };
    ui::card()
        .flex()
        .flex_col()
        .gap(u(sp::S5))
        .px(u(sp::S7))
        .py(u(sp::S6))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(sp::S5))
                .child(ui::brand_tile(who, size::CONTROL_SM, 16.))
                .child(div().text_size(u(text::CONTROL)).font_weight(FontWeight::SEMIBOLD).child(name))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S3))
                        .text_size(u(text::XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tone.solid())
                        .child(ui::pulse("review-live", div().size(u(7.)).rounded_full().bg(tone.solid())))
                        .child("En direct"),
                )
                .child(div().flex_1())
                .children(agent.choice.clone().map(meta_text))
                .child(meta_text(format!("{} jetons", zyvro_core::cost::format_tokens(agent.tokens))))
                .child(
                    div()
                        .font_family(theme::font_mono())
                        .text_size(u(text::CONTROL))
                        .font_weight(FontWeight::MEDIUM)
                        .font_features(theme::tabular())
                        .child(clock(now.saturating_sub(agent.started_at))),
                ),
        )
        .children(trail(&agent.steps, LIVE_STEPS, zyvro_engine::engine::local_offset_minutes()))
}

/// Étapes en direct montrées dans la revue.
const LIVE_STEPS: usize = 4;

/// Lignes du rapport montrées avant « Tout afficher ».
const REPORT_PREVIEW_LINES: usize = 18;

/// Le rapport complet de la session (un audit, une analyse…), mis en forme
/// simplement : titres, puces, tableaux en chasse fixe.
fn report_body(report: &str, open: bool, cx: &mut Context<Workspace>) -> Div {
    let lines: Vec<&str> = report.lines().collect();
    let long = lines.len() > REPORT_PREVIEW_LINES;
    let shown = if open || !long { lines.len() } else { REPORT_PREVIEW_LINES };
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S1))
        .children(lines[..shown].iter().map(|line| report_line(line)))
        .when(long, |c| {
            c.child(
                div().pt(u(sp::S3)).child(
                    ui::button("report-toggle", if open { "Réduire" } else { "Tout afficher" }, ButtonKind::Ghost, None, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(r) = this.review.as_mut() {
                                r.full_report = !r.full_report;
                            }
                            cx.notify();
                        },
                    )),
                ),
            )
        })
}

fn report_line(line: &str) -> AnyElement {
    let trimmed = line.trim_end();
    if trimmed.trim().is_empty() {
        return div().h(u(sp::S3)).into_any_element();
    }
    if let Some(title) = trimmed.strip_prefix('#') {
        return div()
            .pt(u(sp::S3))
            .text_size(u(text::BASE))
            .font_weight(FontWeight::SEMIBOLD)
            .child(title.trim_start_matches('#').trim().to_owned())
            .into_any_element();
    }
    if trimmed.trim_start().starts_with('|') {
        // Une ligne de séparation de tableau n'apporte rien à l'écran.
        if trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            return div().into_any_element();
        }
        return div()
            .font_family(theme::font_mono())
            .text_size(u(text::XS))
            .text_color(theme::text_secondary())
            .child(trimmed.to_owned())
            .into_any_element();
    }
    div()
        .text_size(u(text::CONTROL))
        .line_height(relative(leading::NORMAL))
        .text_color(theme::text_secondary())
        .child(crate::markdown::plain_text(trimmed))
        .into_any_element()
}

/// Largeur du nom d’une vérification (« Format ») : une largeur de texte, hors échelle.
const GATE_W: f32 = 56.;

/// Lignes de sortie montrées pour un échec ; le reste est dans le journal.
const OUTPUT_LINES: usize = 24;

/// L'état des vérifications, à droite de l'en-tête de section.
fn checks_meta(run: Option<&CheckRun>, running: bool) -> AnyElement {
    let pill = match run {
        _ if running => ui::pill("En cours", Some(Tone::Running), true),
        Some(r) if r.dirty => ui::pill("Pas lancées", Some(Tone::Attention), true),
        Some(r) if r.passed() => ui::pill("Réussies", Some(Tone::Success), true),
        Some(_) => ui::pill("Échec", Some(Tone::Danger), true),
        None => ui::pill("En attente", None, true),
    };
    div()
        .flex()
        .items_center()
        .gap(u(sp::S4))
        .when_some(run.filter(|_| !running), |d, r| d.child(ui::mono(format!("commit {}", &r.commit[..r.commit.len().min(7)]))))
        .child(pill)
        .into_any_element()
}

/// Les vérifications du projet lancées par Atlas Editor sur le dernier commit vérifié.
fn checks_body(run: Option<&CheckRun>, running: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S5))
        .when(running, |c| c.child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child("Atlas Editor lance les vérifications du projet sur sa branche.")))
        .when_some(run.filter(|r| r.dirty && !running), |c, _| {
            c.child(
                div()
                    .text_size(u(text::SM))
                    .text_color(Tone::Attention.text())
                    .child("Pas lancées : le dossier de travail avait des modifications non commitées."),
            )
        })
        .when_some(run.filter(|_| !running), |c, r| {
            c.children(r.results.iter().map(|res| {
                let tone = match res.status {
                    CheckStatus::Passed => Some(Tone::Success),
                    CheckStatus::Failed | CheckStatus::TimedOut => Some(Tone::Danger),
                    CheckStatus::Skipped | CheckStatus::Unneeded => None,
                };
                let lines: Vec<&str> = res.output.trim().lines().collect();
                let shown = lines[lines.len().saturating_sub(OUTPUT_LINES)..].join("\n");
                div()
                    .flex()
                    .flex_col()
                    .gap(u(sp::S3))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(sp::S5))
                            .child(div().w(u(GATE_W)).flex_none().text_size(u(text::SM)).font_weight(FontWeight::SEMIBOLD).child(ui::capitalize(res.gate.label())))
                            .child(div().flex_1().min_w_0().truncate().child(ui::mono(res.command.clone())))
                            .child(meta_text(ui::elapsed(res.duration_ms)))
                            .child(ui::pill(ui::capitalize(res.status.label()), tone, true))
                            // La sortie entière, pour la coller ailleurs (seules les dernières lignes s'affichent).
                            .when(res.status != CheckStatus::Passed && !res.output.trim().is_empty(), |d| {
                                d.child(ui::copy_button(format!("check-out-{:?}-{}", res.gate, res.duration_ms), res.output.clone()))
                            }),
                    )
                    .when(res.status != CheckStatus::Passed && !shown.is_empty(), |d| {
                        d.child(
                            ui::inset()
                                .px(u(sp::S5))
                                .py(u(sp::S4))
                                .font_family(theme::font_mono())
                                .text_size(u(text::XS))
                                .line_height(relative(leading::NORMAL))
                                .text_color(theme::text_secondary())
                                .child(shown),
                        )
                    })
            }))
        })
}

/// L'état de la relecture, à droite de l'en-tête de section.
fn reviews_meta(reviews: &[AgentReview], running: bool) -> AnyElement {
    let rounds = reviews.len();
    div()
        .flex()
        .items_center()
        .gap(u(sp::S4))
        .when(rounds > 1, |d| d.child(meta_text(ui::plural(rounds, "tour"))))
        .map(|d| match reviews.last() {
            _ if running => d.child(ui::pill("En cours", Some(Tone::Running), true)),
            Some(r) => d.child(ui::pill(r.verdict.label(), Some(verdict_tone(r.verdict)), true)),
            None => d,
        })
        .into_any_element()
}

fn verdict_tone(v: Verdict) -> Tone {
    match v {
        Verdict::Approve => Tone::Success,
        Verdict::Changes => Tone::Attention,
    }
}

/// La relecture croisée : chaque tour, le plus récent d'abord.
fn reviews_body(reviews: &[AgentReview]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S7))
        .when(reviews.is_empty(), |c| c.child(div().text_size(u(text::SM)).text_color(theme::text_secondary()).child("Le relecteur relit les changements de la session.")))
        .children(reviews.iter().enumerate().rev().map(|(i, r)| {
            div()
                .flex()
                .flex_col()
                .gap(u(sp::S3))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(sp::S4))
                        .child(ui::pill(r.verdict.label(), Some(verdict_tone(r.verdict)), true))
                        .child(meta_text(format!("Tour {} · {}", i + 1, r.by))),
                )
                .child(div().text_size(u(text::BASE)).line_height(relative(leading::RELAXED)).child(r.summary.clone()))
                .children(r.findings.iter().map(|f| {
                    let tone = match f.severity {
                        Severity::Blocking => Some(Tone::Danger),
                        Severity::Major => Some(Tone::Attention),
                        Severity::Minor => None,
                    };
                    let place = match (&f.file, f.line) {
                        (Some(file), Some(line)) => Some(format!("{file}:{line}")),
                        (Some(file), None) => Some(file.clone()),
                        _ => None,
                    };
                    div()
                        .flex()
                        .items_start()
                        .gap(u(sp::S4))
                        .pl(u(sp::S2))
                        .child(div().flex_none().child(ui::pill(ui::capitalize(f.severity.label()), tone, true)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(u(sp::S1))
                                .when_some(place, |d, p| d.child(ui::mono(p)))
                                .child(div().text_size(u(text::SM)).line_height(relative(leading::NORMAL)).child(f.text.clone())),
                        )
                }))
        }))
}

fn note_box(input: Entity<TextareaState>, focused: bool, cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .id("review-note")
        .key_context("ReviewNote")
        .on_action(cx.listener(|this, _: &act::Close, w, cx| this.close_note(w, cx)))
        .flex()
        .flex_col()
        .gap(u(sp::S4))
        .child(ui::label("Changements demandés"))
        .child(ui::input_frame(focused, false).px(u(sp::S6)).py(u(sp::S5)).line_height(relative(leading::NORMAL)).child(Textarea::new(&input)))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(sp::S4))
                .child(div().flex_1().min_w_0().text_size(u(text::XS)).text_color(theme::text_tertiary()).child("La session reprend avec ce retour, sur sa branche."))
                .child(ui::actions([
                    ui::button("note-cancel", "Annuler", ButtonKind::Ghost, Some("Échap"), false).on_click(cx.listener(|this, _, w, cx| this.close_note(w, cx))),
                    ui::button("note-send", "Renvoyer à la session", ButtonKind::Primary, Some("Entrée"), false)
                        .on_click(cx.listener(|this, _, w, cx| this.send_changes(w, cx))),
                ])),
        )
}

// ---------------------------------------------------------------------------
// Les changements
// ---------------------------------------------------------------------------

fn changes_title(title: &str) -> Div {
    div().flex().flex_wrap().items_baseline().gap_x(u(sp::S5)).pt(u(sp::S4)).child(ui::display(title.to_owned(), text::LG))
}

/// Pendant le calcul : la place des changements, en gris.
fn diff_loading() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S5))
        .child(changes_title("Changements"))
        .child(ui::card().px(u(sp::S7)).py(u(sp::S7)).child(ui::skeleton_lines("diff-loading", 6)))
}

/// Git n'a pas pu donner les changements : une phrase claire, la sortie brute en dessous.
fn diff_error(raw: &str) -> Div {
    let why = if raw.contains("n’existe plus") {
        "Sa branche n’existe plus : il n’y a rien à comparer."
    } else {
        "Git n’a pas pu comparer sa branche à celle d’Atlas Editor."
    };
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S5))
        .child(changes_title("Changements"))
        .child(ui::banner(Tone::Drift, IconName::Alert, "Changements indisponibles", Some(why.into())))
        .child(
            div()
                .id("diff-error-raw")
                .min_w_0()
                .child(ui::mono(ui::capitalize(raw.trim())).truncate())
                .tooltip(ui::tooltip(raw.trim().to_owned())),
        )
}

/// Chemin d'un fichier : le dossier atténué, le nom en évidence. Le dossier
/// se tronque d'abord quand la place manque.
fn path_label(file: &FileView) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_baseline()
        .gap(u(sp::S4))
        .overflow_hidden()
        .child(div().flex_none().text_size(u(text::CONTROL)).font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()).child(file.name.clone()))
        .when(!file.dir.is_empty(), |d| {
            d.child(div().min_w_0().truncate().font_family(theme::font_mono()).text_size(u(text::XS)).text_color(theme::text_disabled()).child(file.dir.clone()))
        })
}

fn counts(added: u32, removed: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(u(sp::S3))
        .font_family(theme::font_mono())
        .font_features(theme::tabular())
        .text_size(u(text::XS))
        .when(added > 0, |d| d.child(div().text_color(Tone::Success.text()).child(format!("+{added}"))))
        .when(removed > 0, |d| d.child(div().text_color(Tone::Danger.text()).child(format!("−{removed}"))))
}

/// L'icône d'un fichier dit ce qui lui arrive : créé, supprimé, renommé, modifié.
fn file_icon(file: &FileView) -> impl IntoElement {
    let (name, color) = if file.created {
        (IconName::Plus, Tone::Success.text())
    } else if file.deleted {
        (IconName::Minus, Tone::Danger.text())
    } else if file.renamed_from.is_some() {
        (IconName::ChevronRight, Tone::Accent.text())
    } else {
        (IconName::File, theme::text_tertiary())
    };
    ui::icon(name, 14., color)
}

/// Le titre des changements et la liste des fichiers ; un clic saute au
/// fichier, rangé à `first_file + i` dans le contenu qui défile.
fn file_index(view: &DiffView, first_file: usize, current: Option<usize>, cx: &mut Context<Workspace>) -> Div {
    let title = if view.merge.is_some() { "Changements apportés par la fusion" } else { "Changements" };
    div()
        .flex()
        .flex_col()
        .gap(u(sp::S5))
        .child(
            changes_title(title)
                .child(meta_text(view.stats.label()))
                .when_some(view.merge.as_deref(), |d, sha| d.child(meta_text(format!("fusion {} · sa branche a été supprimée", &sha[..sha.len().min(7)])))),
        )
        .child(match view.files.is_empty() {
            true => ui::card()
                .px(u(sp::S7))
                .py(u(sp::S6))
                .text_size(u(text::SM))
                .text_color(theme::text_tertiary())
                .child("Aucun changement sur sa branche."),
            false => ui::card().flex().flex_col().p(u(sp::S2)).children(view.files.iter().enumerate().map(|(i, file)| {
                let item = first_file + i;
                let on = current == Some(i);
                div()
                    .id(("diff-index", i))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(u(sp::S5))
                    .h(u(size::ROW_COMPACT))
                    .px(u(sp::S5))
                    .rounded(u(radius::MD))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::bg_selected()))
                    .when(!on, |d| d.hover(|s| s.bg(theme::bg_hover())))
                    .active(|s| s.bg(theme::bg_active()))
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to_file(i, item, cx)))
                    .child(file_icon(file))
                    .child(path_label(file))
                    .child(counts(file.added, file.removed))
            })),
        })
        .when(view.files.len() > 1, |c| {
            c.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(u(sp::S7))
                    .gap_y(u(sp::S3))
                    .px(u(sp::S3))
                    .child(ui::key_hint(&["J", "K"], "fichier suivant, précédent"))
                    .child(ui::key_hint(&["O"], "replier, déplier")),
            )
        })
}

/// Un fichier : en-tête repliable, puis ses blocs. `shown` : lignes à
/// afficher (en-têtes de bloc compris), le reste est derrière un bouton.
fn file_card(index: usize, file: &FileView, open: bool, shown: usize, panel: bool, current: bool, cx: &mut Context<Workspace>) -> Div {
    let badge = if file.created {
        Some("Nouveau".to_owned())
    } else if file.deleted {
        Some("Supprimé".to_owned())
    } else {
        file.renamed_from.as_ref().map(|from| format!("Renommé depuis {from}"))
    };
    // Les gestes du fichier : visibles au survol de l'en-tête (et sur le fichier courant).
    let tools = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(sp::S1))
        .when(!current, |d| d.opacity(0.).group_hover(FILE_HEAD, |s| s.opacity(1.)))
        .child(
            ui::icon_button(("diff-copy", index), IconName::Copy, "Copier le chemin").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.copy_file_path(index, cx);
            })),
        )
        .when(!file.deleted, |d| {
            d.child(ui::icon_button(("diff-reveal", index), IconName::Folder, crate::platform::reveal_label()).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.reveal_file(index, cx);
            })))
            .child(ui::icon_button(("diff-open", index), IconName::External, "Ouvrir avec l’application par défaut").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_file(index, cx);
            })))
        });
    let head = div()
        .id(("diff-head", index))
        .relative()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .h(u(size::ROW_TALL))
        .pl(u(sp::S5))
        .pr(u(sp::S4))
        .bg(if current { theme::bg_selected() } else { theme::bg_raised() })
        .cursor_pointer()
        .group(FILE_HEAD)
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(index, cx)))
        .when(current, |d| d.child(div().absolute().left_0().top(u(sp::S5)).bottom(u(sp::S5)).w(u(3.)).rounded_full().bg(theme::action_primary())))
        .child(ui::chevron(open))
        .child(file_icon(file))
        .child(path_label(file))
        .when_some(badge, |d, b| d.child(div().flex_none().max_w(u(BADGE_MAX_W)).child(ui::tag(b))))
        .when(file.binary, |d| d.child(div().flex_none().child(ui::tag("Binaire"))))
        .child(tools)
        .child(counts(file.added, file.removed));

    let card = div().rounded(u(radius::LG)).overflow_hidden().flex().flex_col().bg(theme::bg_inset()).shadow(theme::shadow(1)).child(head);
    if !open {
        return card;
    }
    if file.binary || file.hunks.is_empty() {
        let why = if file.binary { "Fichier binaire : pas d’aperçu." } else { "Aucune ligne modifiée." };
        return card.child(div().px(u(sp::S7)).py(u(sp::S5)).text_size(u(text::SM)).text_color(theme::text_tertiary()).child(why));
    }
    if shown == 0 {
        return card.child(more_row(index, "Fichier non affiché (limite atteinte).", "Afficher le fichier", cx));
    }

    let gutter_w = file.digits as f32 * DIGIT_W + sp::S5;
    let mut rows: Vec<AnyElement> = Vec::with_capacity(shown);
    let mut budget = shown;
    'hunks: for hunk in &file.hunks {
        if budget == 0 {
            break;
        }
        budget -= 1;
        rows.push(hunk_row(hunk).into_any_element());
        for line in &hunk.lines {
            if budget == 0 {
                break 'hunks;
            }
            budget -= 1;
            rows.push(diff_line(line, panel, gutter_w).into_any_element());
        }
    }
    let rest = file.rows - shown;
    card.child(
        div()
            .id(("diff-body", index))
            .overflow_x_scroll()
            .flex()
            .flex_col()
            .py(u(sp::S2))
            .font_family(theme::font_mono())
            .text_size(u(text::SM))
            .line_height(u(LINE_H))
            .text_color(theme::text_code())
            .children(rows),
    )
    .when(rest > 0, |c| c.child(more_row(index, &format!("{} de plus non affichées (limite atteinte).", ui::plural(rest, "ligne")), "Afficher tout le fichier", cx)))
}

/// Une ligne qui dit ce qui n'est pas affiché, avec le bouton pour l'afficher.
fn more_row(index: usize, what: &str, action: &str, cx: &mut Context<Workspace>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S5))
        .px(u(sp::S7))
        .py(u(sp::S4))
        .bg(theme::bg_panel())
        .child(div().flex_1().min_w_0().text_size(u(text::SM)).text_color(theme::text_secondary()).child(what.to_owned()))
        .child(
            ui::button(("diff-show", index), action.to_owned(), ButtonKind::Secondary, None, true)
                .on_click(cx.listener(move |this, _, _, cx| this.show_file(index, cx))),
        )
}

/// L'en-tête d'un bloc, lisible : « Lignes 120–148 » et la fonction qui le contient.
fn hunk_row(hunk: &HunkView) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(sp::S4))
        .h(u(size::CONTROL_SM))
        .px(u(sp::S6))
        .mt(u(sp::S1))
        .bg(theme::bg_panel())
        .whitespace_nowrap()
        .child(div().flex_none().font_family(theme::FONT_SANS).text_size(u(text::XS)).font_weight(FontWeight::MEDIUM).text_color(theme::text_tertiary()).child(hunk.label.clone()))
        .when_some(hunk.context.clone(), |d, ctx| d.child(div().text_size(u(text::XS)).text_color(theme::text_disabled()).child(ctx)))
}

/// Une ligne de code. En panneau, une seule gouttière (le numéro dans la
/// nouvelle version, celui de l'ancienne pour une ligne retirée) ; en plein
/// écran, les deux.
fn diff_line(line: &LineView, panel: bool, gutter_w: f32) -> Div {
    let (bg, strong, sign, sign_color) = match line.kind {
        LineKind::Added => (Some(theme::diff_add_bg()), theme::diff_add_strong(), "+", Tone::Success.text()),
        LineKind::Removed => (Some(theme::diff_del_bg()), theme::diff_del_strong(), "−", Tone::Danger.text()),
        LineKind::Context => (None, theme::transparent(), " ", theme::text_tertiary()),
    };
    let number = |n: Option<u32>, dim: bool| {
        div()
            .w(u(gutter_w))
            .flex_none()
            .pr(u(sp::S3))
            .text_right()
            .font_features(theme::tabular())
            .text_color(theme::text_disabled())
            .opacity(if dim { 0.6 } else { 1. })
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    let text: AnyElement = match line.strong.clone().filter(|r| !r.is_empty()) {
        Some(range) => StyledText::new(line.text.clone())
            .with_highlights([(range, HighlightStyle { background_color: Some(ui::hsla(strong)), ..Default::default() })])
            .into_any_element(),
        None => line.text.clone().into_any_element(),
    };
    div()
        .flex()
        .h(u(LINE_H))
        .whitespace_nowrap()
        .when_some(bg, |d, bg| d.bg(bg))
        .map(|d| {
            if panel {
                d.child(number(line.new.or(line.old), line.kind == LineKind::Removed))
            } else {
                d.child(number(line.old, false)).child(number(line.new, false))
            }
        })
        .child(div().w(u(sp::S6)).flex_none().text_color(sign_color).child(sign))
        .child(div().flex_1().pr(u(sp::S6)).child(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunk_headers_read_as_line_ranges() {
        assert_eq!(hunk_label("@@ -118,7 +120,29 @@ fn render(&mut self)"), ("Lignes 120–148".to_owned(), Some("fn render(&mut self)".to_owned())));
        assert_eq!(hunk_label("@@ -0,0 +1 @@"), ("Ligne 1".to_owned(), None));
        assert_eq!(hunk_label("@@ -1,3 +1,5 @@"), ("Lignes 1–5".to_owned(), None));
        assert_eq!(hunk_label("@@ -12,4 +11,0 @@ impl Foo"), ("Lignes 12–15 supprimées".to_owned(), Some("impl Foo".to_owned())));
        assert_eq!(hunk_label("@@ -7 +6,0 @@"), ("Ligne 7 supprimée".to_owned(), None));
        assert_eq!(hunk_label("pas un en-tête"), ("pas un en-tête".to_owned(), None));
    }

    #[test]
    fn word_diff_keeps_what_is_shared() {
        // Le chiffre seul change.
        assert_eq!(word_diff("let x = 1;", "let x = 2;"), Some((8..9, 8..9)));
        // Le mot entier, pas seulement sa dernière lettre.
        assert_eq!(word_diff("foo_bar(a)", "foo_baz(a)"), Some((0..7, 0..7)));
        assert_eq!(word_diff("call(alpha)", "call(alpine)"), Some((5..10, 5..11)));
        // Une insertion : rien côté ancien, l'ajout côté nouveau.
        assert_eq!(word_diff("call(a)", "call(a, b)"), Some((6..6, 6..9)));
        // Des caractères sur plusieurs octets.
        assert_eq!(word_diff("café = 1", "café = 22"), Some((8..9, 8..10)));
        // Rien de commun, ou seulement l'indentation : toute la ligne change.
        assert_eq!(word_diff("hello", "world"), None);
        assert_eq!(word_diff("    a", "    b"), None);
        assert_eq!(word_diff("same", "same"), None);
    }

    #[test]
    fn removed_and_added_lines_pair_up_in_order() {
        let lines = [
            (LineKind::Context, "fn main() {"),
            (LineKind::Removed, "    let a = 1;"),
            (LineKind::Removed, "    let b = 2;"),
            (LineKind::Added, "    let a = 10;"),
            (LineKind::Context, "}"),
            (LineKind::Added, "// fin"),
        ];
        let r = pair_ranges(&lines);
        assert_eq!(r[0], None);
        assert_eq!(r[1], Some(12..13));
        assert_eq!(r[3], Some(12..14));
        // Sans paire : pas de surlignage au mot, la teinte de ligne suffit.
        assert_eq!(r[2], None);
        assert_eq!(r[5], None);
    }
}
