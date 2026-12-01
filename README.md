# Zyvro

Un atelier où les agents IA écrivent le code et où l'humain dirige.

Tu donnes une intention. Un agent chef la découpe en tâches et les répartit entre des agents
qui travaillent en parallèle. Tu suis l'avancement sur un tableau ; Zyvro ne te sollicite que
quand une décision te revient vraiment. Tout est conçu d'abord pour les agents : l'interface
humaine n'est qu'une passerelle vers les mêmes actions. Tes décisions et le savoir du projet
sont conservés pour les agents qui viennent après.

## Lancer

```powershell
cargo run -p zyvro -- <dossier du projet>
```

Sans argument, Zyvro ouvre le dossier courant. Il range son journal dans `<projet>/.zyvro/`
(exclu de Git dès l'ouverture). Il faut `codex` (manager) et `claude` (sessions) dans le PATH,
connectés à leurs comptes.

Sur un gros dépôt existant, par exemple un moteur de jeu en workspace Rust, une session à la fois
et des vérifications plus longues pour commencer :

```powershell
$env:ZYVRO_MAX_SESSIONS = "1"; $env:ZYVRO_CHECK_TIMEOUT = "45"; .\target\release\zyvro.exe D:\Projects\kage
```

```powershell
cargo test --workspace
```

## Comment le travail circule

1. **Tu donnes une intention** (Ctrl N).
2. **Le manager** (Codex CLI, sur ton forfait ChatGPT) la découpe en tâches avec
   `zyvro_plan_commit` : brief, rôle, budget en jetons, dépendances. Il tourne en lecture seule
   et s'arrête dès le plan engagé. Il part de la **carte du projet** (voir plus bas) et n'explore
   le dépôt que pour ce qu'elle ne couvre pas.
3. **Les sessions** (Claude Code) prennent les tâches prêtes dont les dépendances sont
   satisfaites, chacune dans son worktree Git (`.zyvro/worktrees/T-n`, branche `zyvro/T-n`).
   Elles rendent compte par les outils Zyvro, enregistrent ce qu'elles apprennent dans le savoir,
   committent sur leur branche puis passent la tâche en revue.
4. **Tu n'interviens que pour décider** : les questions du manager, et les commandes qu'une
   session veut lancer hors de ce qui est accordé d'office. Elles arrivent dans Needs you ;
   tu réponds d'un clic ou d'une touche, la session attend ta réponse (jusqu'à 24 h).
5. **Zyvro vérifie** : il lance lui-même les commandes du projet (build, tests, format) sur le
   dernier commit de la branche, dans le worktree de la tâche, une à la fois, 20 minutes au plus
   chacune. Si le worktree a des modifications non commitées ou si une vérification échoue, la
   session reprend avec la fin de la sortie ; au second échec, c'est à toi de trancher. La sortie
   complète est dans `.zyvro/logs/checks-T-n-….log`.
6. **Un second agent relit ensuite** : un relecteur Codex (un autre modèle que la session, sur
   ton forfait ChatGPT, en lecture seule dans le worktree) reçoit le brief, le compte rendu et le
   diff, puis rend son verdict avec `zyvro_review_submit`. S'il trouve de vrais problèmes, la
   session reprend avec ses remarques (fichier, ligne, gravité) sans te déranger. Après deux tours
   sans accord, ou si la relecture n'a pas pu se faire, c'est à toi de trancher.
7. **Tu relis** : une décision « Revue à faire » résume ce que la session a fait, l'ampleur du
   changement, le résultat des vérifications et l'avis du relecteur. La revue (touche O, ou un
   clic sur la carte du tableau) montre son compte rendu, le brief du manager, les vérifications
   (avec la sortie d'un échec), chaque tour de relecture et le diff de sa branche.
   - **Approuver (A)** : Zyvro fusionne la branche dans la branche courante du projet
     (`--no-ff`, un commit « Fusionne T-n : … »), puis supprime le worktree et la branche. Il ne
     fusionne que dans une branche propre ; en cas de conflit, la fusion est annulée entièrement
     et il te propose de confier le conflit à une session ou de réessayer.
   - **Demander des changements (C)** : tu écris ton retour, la session reprend sa conversation
     avec lui sur sa branche, puis repasse la tâche en revue (relue à nouveau avant toi).

Une session ne peut pas valider elle-même sa revue, son approbation ou sa fusion : ces barrières
passent par le relecteur, par toi ou par Zyvro, et jamais l'auteur d'une tâche ne la relit. Une
fois les vérifications acceptées, elle ne déclare plus non plus build, tests ou format : Zyvro les
constate. Toute nouvelle session sur une tâche remet ces barrières à zéro.

**Les commandes de vérification** : au premier démarrage sur un dépôt, Zyvro devine celles du
projet (Cargo, npm/pnpm/yarn, Go, pytest et ruff) et te les propose une fois, puisqu'elles
exécutent le code écrit par les sessions. Rien ne tourne sans ton accord ; une fois acceptées, les
sessions peuvent aussi les lancer sans te demander. Tu les changes dans les Réglages (ou par
`zyvro_checks_set`, réservé à l'humain) ; la proposition, si elle attendait, est close.

Dans un workspace Rust, une commande peut se limiter à ce que la tâche a touché : `{packages}` y
devient `-p a -p b` (les crates dont un fichier a changé, d'après leurs manifestes sur la branche),
`--workspace` si `Cargo.toml`, `Cargo.lock` ou `.cargo/` ont changé, et la commande n'est pas
lancée si aucune crate n'est touchée (« rien à vérifier »). Zyvro le propose de lui-même pour un
workspace (`cargo test {packages}`…) ; pour kage, c'est son propre gate :
`cargo xtask gate {packages}`. Chaque commande a 30 minutes au plus (`ZYVRO_CHECK_TIMEOUT`).

Accordé d'office aux sessions : les modifications de fichiers dans leur worktree, Git en lecture,
en commit et en fusion, les outils Zyvro. « Pour la session » accorde un outil pour toute la
tâche. Une nouvelle demande d'une session remplace celles qu'elle a abandonnées.

Si quelque chose bloque, Zyvro pose la question lui-même : manager qui n'a pas pu découper
(« Relancer / Abandonner »), session en échec (« Relancer / Laisser »), budget atteint
(« +50 % et continuer / Arrêter » ; la session reprend sa conversation là où elle en était).

### Coûts et limites des abonnements

Chaque lancement d'agent est compté dans le journal : jetons (entrée, sortie, cache écrit, cache
relu), durée, modèle, et le coût au prix public de l'API quand la CLI le donne (Claude Code le
donne, même sur abonnement). Rien n'est estimé : ce sont les chiffres des CLI. Le budget d'une
tâche se compte en jetons hors relectures de cache, corrigé par le résultat final de la session
(le flux de Claude Code sous-compte les jetons de sortie).

Claude Code rapporte aussi, à chaque session, l'état des limites de l'abonnement (par exemple la
limite de la semaine à 95 %, réinitialisée vendredi à 9 h). Zyvro s'en sert :

- à partir de 80 %, le manager en est informé et découpe plus court ;
- à partir de 90 %, Zyvro te demande avant de lancer une nouvelle session (« Continuer jusqu'à la
  limite / Attendre la réinitialisation »), une seule fois par fenêtre de limite ; les sessions en
  cours continuent ;
- limite atteinte : plus aucune session jusqu'à la réinitialisation, et une session arrêtée par
  la limite repart d'elle-même ensuite, sans être comptée en échec.

Codex ne rapporte pas ses limites en mode `exec`. Zyvro les demande à son app-server
(`codex app-server`, requête `account/rateLimits/read`) : au démarrage, après chaque lancement
du manager ou du relecteur, et à la demande (« Relire Codex » dans Coûts). Une lecture prend
environ une seconde et ne consomme rien ; seule une limite qui a changé est journalisée. Les
mêmes règles s'appliquent au forfait ChatGPT : à partir de 90 %, Zyvro te demande avant de lancer
le manager ou le relecteur ; limite atteinte (ou attente choisie), plus de manager, et tu relis
les tâches sans relecteur.

Essayé de bout en bout le 1er décembre 2026 sur un petit dépôt : quatre intentions découpées
par Codex (30 à 70 s chacune), des sessions Claude Code committant sur leur branche (13 à 25 k
jetons hors cache chacune), des permissions shell traitées dans Needs you, quatre revues
approuvées et fusionnées dans `main`, une fusion bloquée par une modification non commitée puis
réessayée, et une demande de changements reprise par la session (4 k jetons pour la reprise).
Le même jour, avec la limite hebdomadaire Claude réellement à 95 % : une intention découpée par
Codex (45 k jetons hors cache, 1 min, enregistrés), puis la question de quota posée au lieu de
lancer la session ; « Attendre » a tenu, y compris après un redémarrage de Zyvro.
Puis la relecture croisée, sur une branche volontairement fautive (une ligne de trop, un autre
fichier modifié malgré le brief) : le relecteur Codex a relevé les deux écarts en 44 s (31 k
jetons hors cache) et renvoyé la tâche à sa session ; la version corrigée a été approuvée au
second tour, et la décision « Revue à faire » est arrivée avec son avis.
Puis les vérifications, avec un test `npm test` exigeant une seule ligne dans NOTES.md : Zyvro a
proposé la commande, l'a lancée une fois acceptée (0,6 s), a renvoyé la version fautive à sa
session avec la sortie du test, t'a passé la main au second échec, puis a laissé la version
corrigée aller au relecteur Codex, qui l'a approuvée.

## Architecture

```
crates/
  zyvro-core/    Le domaine, sans interface ni entrée-sortie : intentions, tâches, décisions,
                 savoir, journal d'événements, et les outils typés qui les manipulent.
  zyvro-engine/  Le moteur d'un projet : journal sur disque, état en mémoire, serveur MCP local,
                 orchestrateur des agents. Binaire `zyvro-serve` : le serveur MCP seul.
  zyvro-app/     Binaire `zyvro` : l'interface native (GPUI), branchée sur le moteur.
design/zds.css   Design system Zyvro d'origine (référence des tokens).
```

### Le journal

Tout ce qui arrive dans un projet est un événement, ajouté à la fin de
`.zyvro/events.jsonl` (une ligne JSON par événement) et synchronisé sur disque avant d'être
visible. Rien n'est réécrit : l'état se reconstruit en rejouant le fichier. Une ligne tronquée
par un arrêt brutal est ignorée sans abîmer la suite. Un verrou empêche deux instances d'écrire
dans le même projet. Zyvro y consigne aussi ce qu'il constate lui-même, hors de tout outil : la
consommation de chaque lancement d'agent et les limites rapportées par les abonnements. En
mémoire, il n'en garde que des totaux par jour et par tâche et les 200 derniers lancements. Les
sorties complètes des agents vont dans `.zyvro/logs/`, jamais en mémoire ni dans le contexte
d'un agent. `.zyvro/` est exclu de Git localement (`.git/info/exclude`), sans toucher au
`.gitignore` du projet.

**Au long cours.** Le travail terminé quitte la mémoire au bout d'une semaine : tâche fusionnée
(ou d'une intention abandonnée) sans décision ouverte, ses décisions closes, ses relectures et
vérifications, puis l'intention close dont plus aucune tâche n'est en mémoire. Il reste dans le
journal ; une tâche archivée compte toujours comme faite pour ses dépendances, et les numéros
continuent après elle. Les réponses aux questions de quota restent le temps de leur fenêtre, et le
savoir du projet reste entier. L'archivage se fait aussi pendant le rejeu, tous les 1 000
événements : la mémoire ne monte jamais au-delà du travail vivant.

Mesuré sur un journal fabriqué de deux ans de travail intensif (15 000 tâches passées chacune par
session, permission, vérifications, relecture, revue et fusion ; 287 000 événements, 107 Mo) :
ouverture en 0,46 s, **+4 Mo** de mémoire au lieu de +88 Mo sans archivage. Le banc d'essai :
`cargo run --release -p zyvro-engine --example journal_bench -- <dossier> [tâches]`.

**La carte du projet.** Un texte court (6 000 caractères au plus) qui dit où vivent les choses,
comment on construit et teste, et les conventions qui comptent. Zyvro la donne d'office au manager
et à chaque session ; le manager l'écrit après sa première exploration, et les agents la
réécrivent quand leur travail la rend fausse (`zyvro_project_map_update`, versionnée). Essayé sur
le dépôt de Zyvro : la première intention (sans carte) a coûté au manager 40 k jetons hors cache
et 3 commandes d'exploration, la suivante (avec carte) 31 k et 2 commandes ciblées.

**Le savoir du projet.** Les décisions de l'humain (ses réponses aux questions des agents, ou ce
qu'il écrit lui-même), les conventions, les faits et les leçons. Il reste vrai avec le temps :

- **Trouvé** : la recherche classe par pertinence (d'abord le nombre de mots de la requête
  trouvés, puis où : titre, étiquettes, texte), sans tenir compte des accents, des pluriels ni des
  mots vides ; une question en langage courant suffit. Avant, tous les mots devaient apparaître :
  dans les journaux d'essai, 18 recherches d'agents sur 20 ne trouvaient rien.
- **Donné d'office** : le manager, chaque session et le relecteur reçoivent avec leur consigne les
  entrées qui s'appliquent à leur travail (celles qui partagent au moins deux termes avec lui, et
  les décisions de l'humain qui en partagent un), six au plus.
- **Tenu à jour** : une entrée fausse se corrige (`zyvro_knowledge_update`, avec ce qui change)
  ou se retire (`zyvro_knowledge_retire`, avec la raison et son remplaçant) ; une entrée retirée
  n'est plus proposée mais reste lisible. Une nouvelle entrée qui dit la même chose qu'une
  autre est refusée, avec un renvoi vers l'existante. Chaque entrée garde la tâche où un agent l'a
  apprise.
- **À l'humain** : seul l'humain écrit une décision, et seul lui corrige ou retire ses décisions et
  ce qu'il a écrit ; un agent qui les trouve fausses doit lui poser la question.

Essayé sur le dépôt d'essai, sans aucune commande possible pour le manager : pour « ajouter à
NOTES.md une ligne qui explique comment lancer les tests », il n'a fait que deux appels (écrire la
carte, engager le plan), et son brief reprend ce que dit le savoir (tests par `npm test`, NOTES.md
sur une seule ligne) : 27 k jetons et 34 s, contre 45 k et 62 s pour une intention comparable avant.

### Les outils : la même surface pour l'humain et les agents

L'interface appelle les mêmes outils que les agents, avec les mêmes règles. Chaque outil a une
entrée typée dont le schéma JSON est publié aux agents.

| Outil                     | Qui                      | Effet                                                     |
| ------------------------- | ------------------------ | --------------------------------------------------------- |
| `zyvro_intent_submit`     | humain, manager          | Donne une intention                                       |
| `zyvro_intent_update`     | humain, manager, Zyvro   | Clôt, abandonne ou rouvre une intention                   |
| `zyvro_plan_commit`       | manager                  | Découpe une intention (dépendances, rôles, budgets ; cycles et budgets écrits en milliers refusés) |
| `zyvro_task_update`       | agents, manager, humain  | Étape, barrières, consommation, activité, exception       |
| `zyvro_ask_human`         | agents, manager, Zyvro   | Crée une décision dans Needs you                          |
| `zyvro_decision_wait`     | tous                     | Attend la réponse (jusqu'à 10 min)                        |
| `zyvro_decision_resolve`  | humain, Zyvro ; manager pour les permissions | Répond ; une réponse humaine à une question devient du savoir |
| `zyvro_permission_request`| sessions (automatique)   | Outil de permission de Claude Code : la demande devient une décision |
| `zyvro_knowledge_record` / `_search` | tous (décisions : humain) | Enregistre (doublons refusés) et cherche, par pertinence, dans le savoir du projet |
| `zyvro_knowledge_update` / `_retire` | tous ; ce qui vient de l'humain : lui seul | Corrige ou retire une entrée du savoir |
| `zyvro_costs`             | tous                     | Jetons consommés (jour, 7 et 30 jours, par tâche) et limites des abonnements |
| `zyvro_review_submit`     | relecteur (jamais l'auteur) | Rend la relecture croisée demandée : verdict, résumé, points précis |
| `zyvro_checks_set`        | humain, Zyvro sur ton accord | Commandes de vérification du projet (build, tests, format) |
| `zyvro_project_map` / `_update` | tous (lecture) ; agents, humain (écriture) | La carte du projet, lue et réécrite en entier |
| `zyvro_tasks_list`, `zyvro_intents_list`, `zyvro_decision_get`, `zyvro_project_status` | tous | Lecture |

Le serveur MCP écoute sur `127.0.0.1` (port choisi par le système). Chaque agent reçoit un jeton
(`Authorization: Bearer …`) qui dit qui il est, révoqué à la fin de son travail ; sans jeton
connu, aucun outil ne s'exécute.

## Mémoire : natif et sobre

L'interface est en **GPUI**, le moteur d'interface rendu sur GPU de l'éditeur Zed (celui que
Discord a choisi pour réécrire son client en Rust), via `gpui-kit` sans ses composants stylés.
Le moteur et l'orchestrateur tournent dans le même processus, sur un seul thread tokio, et ne
gardent en mémoire que l'état courant.

Mesuré fin novembre 2026 (build release, arbre de processus complet) :

| Ce qui tourne                                  | Processus | Mémoire de travail | Mémoire privée |
| ---------------------------------------------- | --------- | ------------------ | -------------- |
| Ancienne coque Dioxus + WebView2               | 7         | 362 Mo             | 187 Mo         |
| Zyvro (GPUI + moteur + serveur MCP)            | 1         | 60 Mo              | 90 Mo          |
| Une session Claude Code, au repos              | 1         | 220 Mo             | 470 Mo         |
| Codex CLI (`codex exec`), au repos             | 1         | 33 Mo              | 16 Mo          |

La RAM se joue donc sur les sessions. Ce qui la tient :

- un agent n'existe que le temps de son travail ; le manager s'arrête dès le plan engagé ;
- les sessions simultanées sont plafonnées (2 par défaut) ;
- chaque agent est rattaché à un Job Object Windows : il meurt avec Zyvro, même en cas d'arrêt
  brutal, avec ses propres sous-processus ; aucune session ne reste orpheline ;
- les sessions n'ont que le serveur MCP de Zyvro (`--strict-mcp-config`).

## Réglages

Variables d'environnement : `ZYVRO_MAX_SESSIONS` (2), `ZYVRO_SESSION_MODEL` (`sonnet`),
`ZYVRO_AGENTS=off` (aucun lancement au démarrage), `ZYVRO_REVIEW=off` (pas de relecture croisée :
tu relis seul), `ZYVRO_CHECK_TIMEOUT` (minutes par commande de vérification, 30),
`ZYVRO_CODEX`, `ZYVRO_CLAUDE` (chemins des CLI). La palette propose aussi « Suspendre ou reprendre les agents ». Sans dépôt Git, les
sessions sont désactivées (chaque session a besoin de son worktree) ; le manager fonctionne.

En build de debug, `zyvro` affiche au démarrage l'URL MCP et un jeton manager, pour brancher un
agent à la main ; `zyvro-serve` fait de même sans interface.

## Écrans

- **Passerelle** : décisions en attente (réponse recommandée en un clic), intentions à
  découper, tâches qui avancent.
- **Needs you** : chaque décision sous la même forme — pourquoi, quoi, quel risque, commande
  exacte, réponses. Les touches affichées (1, 2, A, S, R…) répondent à la première décision.
- **Tâches** : le tableau de « prête » à « approuvée », budget, voie, barrières, exception en
  tête. Une carte ouvre la **revue** de la tâche : compte rendu, brief, tours de relecture croisée
  (verdict, points avec fichier, ligne et gravité), diff (numéros de ligne, ajouts et retraits), et
  la décision en cours avec ses touches (A, C, F ; Échap pour revenir).
- **Agents** : ceux qui travaillent (manager, sessions, relecteurs ; jetons, cible, depuis quand),
  puis le journal du manager.
- **Savoir** : la carte du projet en tête (version, auteur, dernier changement), puis les
  décisions de l'humain, conventions, faits, leçons, cherchés comme les agents les cherchent (les
  plus pertinents d'abord). « Ajouter » écrit une entrée (son type, son titre, son texte, ses
  étiquettes) ; chaque entrée se corrige ou se retire avec sa raison, et garde sa provenance
  (décision, tâche) et ses corrections. Les entrées retirées sont masquées, affichables à la
  demande. Pendant la saisie, les raccourcis à lettres se taisent.
- Les **Réglages** disent aussi combien de travail terminé a été archivé.
- **Réglages** : projet, serveur MCP, façon dont les agents sont lancés, et les vérifications du
  projet à modifier (un champ par commande ; Entrée enregistre, Échap quitte le champ ; « Proposer
  d'après le dépôt » remplit les champs sans enregistrer). Pendant la saisie, les raccourcis à
  lettres (G puis P…) se taisent.
- **Coûts** : limites des abonnements (jauge grise, orange dès 80 %, rouge dès 90 %, date de
  réinitialisation et ton choix éventuel), consommation du jour, de 7 et 30 jours, histogramme
  des 14 derniers jours (Claude et Codex), tâches les plus coûteuses, derniers lancements. La barre
  d'état résume la limite la plus tendue de Claude et de Codex, et les jetons du jour.

## Raccourcis

| Touches            | Action                                                |
| ------------------ | ----------------------------------------------------- |
| Ctrl N             | Donner une intention (Ctrl Entrée pour envoyer)       |
| Ctrl K             | Palette de commandes                                  |
| G puis P/N/T/A/C/B | Passerelle, Needs you, Tâches, Agents, Coûts, Savoir  |
| Ctrl ,             | Réglages                                              |
| Ctrl + / - / 0     | Zoom                                                  |
| Alt                | Menu de l'app                                         |
| Échap              | Fermer menu, palette ou fenêtre                       |

## Prochaines étapes

1. Mesurer la RAM d'une session au travail (et pas seulement au repos) pour régler le plafond,
   une fois la limite Claude de la semaine réinitialisée.
2. Un instantané de l'état quand le journal deviendra vraiment gros : à deux ans de travail
   intensif l'ouverture prend 0,46 s, elle en prendrait environ 2,5 à dix ans.
3. Montrer l'historique archivé (lu depuis le journal sur disque) à qui veut remonter le temps.
