# Atlas Editor — guide détaillé

Ce guide décrit tout le fonctionnement d'Atlas Editor, avec les essais qui l'ont façonné. Pour
l'installer et le découvrir, commence par le [README](../README.md).

Un atelier où les agents IA écrivent le code et où l'humain dirige.

Tu donnes une intention. Un agent chef la découpe en tâches et les répartit entre des agents
qui travaillent en parallèle. Tu suis l'avancement sur un tableau ; Atlas Editor ne te sollicite que
quand une décision te revient vraiment. Tout est conçu d'abord pour les agents : l'interface
humaine n'est qu'une passerelle vers les mêmes actions. Tes décisions et le savoir du projet
sont conservés pour les agents qui viennent après.

## Lancer

```powershell
cargo run -p zyvro -- <dossier du projet>
```

Atlas Editor rouvre les projets de la dernière fois, plus celui passé en argument, qu'il montre ; la
toute première fois sans argument, le dossier courant. Il range le journal de chaque projet dans
`<projet>/.zyvro/` (exclu de Git dès l'ouverture). Il faut `codex` (manager) et `claude`
(sessions) dans le PATH, connectés à leurs comptes.

**Plusieurs projets.** Un onglet par projet dans la barre de titre, avec sa pastille (au travail,
t'attend) et le nombre de décisions qui t'attendent. « + » ou Ctrl O ouvre un dossier comme
projet ; la croix d'un onglet (au survol) le ferme et arrête ses agents. Les projets qui ne sont
pas à l'écran continuent : leurs agents travaillent, leurs décisions arrivent en notification
(« kage · Plan à lancer · … ») et un clic sur la notification ouvre le bon projet ; l'icône dit
combien de décisions t'attendent, et où. Chaque onglet retrouve la vue qu'il montrait. La liste
est retenue d'un lancement à l'autre (`%APPDATA%\Atlas Editor\projects.json`, 8 projets au plus).
Relancer `atlas-editor <dossier>` pendant qu'Atlas Editor tourne n'en démarre pas un second : le dossier
s'ouvre dans un onglet de la fenêtre existante, qui revient au premier plan (port local et jeton
dans `%APPDATA%\Atlas Editor\instance.json`). Chaque projet ouvert ajoute un thread et l'état de son
journal (quelques Mo) ; le nombre de sessions et la mémoire libre se règlent par projet.

**Fermer la fenêtre ne quitte pas Atlas Editor** : elle se cache, les agents continuent, et l'icône de
Atlas Editor reste dans la zone de notification (un Z bleu, avec une pastille ambre quand une décision
t'attend ; son infobulle dit combien). Un clic la rouvre ; son clic droit propose « Quitter
Atlas Editor », comme le menu de l'app, et quitter arrête les agents.

Sur un gros dépôt existant, par exemple un moteur de jeu en workspace Rust, une session à la fois
et des vérifications plus longues pour commencer :

```powershell
$env:ZYVRO_MAX_SESSIONS = "1"; $env:ZYVRO_CHECK_TIMEOUT = "45"; .\target\release\atlas-editor.exe D:\Projects\kage
```

```powershell
cargo test --workspace
```

**Build de production.** `powershell -ExecutionPolicy Bypass -File tools\dist.ps1` compile avec
le profil `dist` (celui de release, avec la LTO complète) et assemble
`dist\AtlasEditor-<version>-windows-x64\` et son `.zip` : `atlas-editor.exe` (sans console, avec son icône et
ses informations de version), `atlas-editor-serve.exe`, `installer.ps1` et `LISEZMOI.txt`.
`installer.ps1` installe pour toi seul, sans droits d'administrateur, dans
`%LOCALAPPDATA%\Programs\Atlas Editor`, avec « Atlas Editor » dans le menu Démarrer (`-Desktop` : un raccourci
sur le Bureau ; `-Uninstall` : tout retirer, sauf les journaux des projets et leur liste).
L'icône est dessinée d'après le logo par `crates/zyvro-app/resources/make_icon.py` (Pillow).

**macOS.** `./tools/dist-macos.sh` se lance sur le Mac (Apple Silicon ou Intel). Il compile avec
le même profil, assemble `dist/Atlas Editor.app` et son `.zip`, et `--install` le copie dans
`/Applications`. L'app contient `atlas-editor`, `atlas-editor-serve`, une icône `.icns` tirée de
`resources/atlas-editor-mac.png` (grille d'Apple) et un `Info.plist` ; elle a une signature locale.
Il faut les outils en ligne de commande d'Apple (`xcode-select --install`) et Rust. GPUI compile
ses shaders au lancement, Xcode complet n'est donc pas nécessaire. Ce qui change sur Mac :

- les raccourcis de l'app sont sur ⌘ (⌘K, ⌘N, ⌘O, ⌘,, ⌘J, ⌘F, ⌘1…⌘9), et les touches
  s'affichent ⌘ ⇧ ⌥. Ceux des shells et des onglets gardent Contrôle (⌃` et ⌃Tab : ⌘` et ⌘Tab
  sont à macOS). Dans un shell, ⌘C et ⌘V copient et collent, ⌃C reste au programme, et Option
  compose `{ [ | ~` sur un clavier français ;
- la fenêtre a les trois boutons de macOS à gauche. La barre de titre la déplace, un double-clic
  l'agrandit. Fermer la fenêtre (ou ⌘W, ⌘H) cache Atlas Editor : les agents continuent, et l'icône du
  Dock le ramène. ⌘Q quitte et arrête les agents ;
- lancée depuis le Finder ou le Dock, une app ne reçoit pas le PATH du terminal. Atlas Editor lit donc
  celui de ton shell de connexion (`.zprofile`, `.zshrc`) et ajoute Homebrew, `~/.cargo/bin`,
  `~/.local/bin`, npm et bun : `claude`, `codex`, `gh`, `git` et `cargo` sont trouvés. Le premier
  lancement sans projet retenu demande le dossier d'un projet. Un dossier déposé sur l'icône du
  Dock, ou `open -a "Atlas Editor" <dossier>`, s'ouvre dans un onglet ;
- les réglages sont dans `~/Library/Application Support/Atlas Editor/`, et les notifications passent
  par le Centre de notifications ;
- chaque agent et chaque vérification démarrent dans leur propre groupe de processus. Les
  arrêter arrête aussi ce qu'ils ont lancé (cargo, tests), et quitter Atlas Editor les arrête tous : c'est
  l'équivalent du Job Object de Windows. L'heure locale et la mémoire libre (pages libres,
  inactives, purgeables) sont lues sur le système.

**Mises à jour automatiques.** Une version se publie avec
`powershell -ExecutionPolicy Bypass -File tools\release.ps1 0.2.0`. Le script part de `main`
propre, passe la version du workspace (Cargo.toml et Cargo.lock) à la nouvelle, la commite, pose le tag `v0.2.0`
et pousse (`-NoPush` : tout sauf pousser). Le tag déclenche `.github/workflows/release.yml` :
- il vérifie que le tag et Cargo.toml disent la même version ;
- il construit Windows (`tools\dist.ps1`) et macOS universel (`tools/dist-macos.sh --universal`,
  Apple Silicon et Intel réunis par `lipo`) ;
- il publie la release avec les deux archives et la liste des commits depuis la précédente.

Les Atlas Editor installés regardent la dernière release toutes les 6 heures, avec le GitHub CLI
s'il est connecté (il suffit aussi pour un dépôt privé), sinon avec `curl` et l'API publique de
GitHub. Aucun jeton n'est rangé dans l'app. Une version plus récente est
téléchargée et dépliée en arrière-plan, puis Atlas Editor l'annonce (toast, et notification si la fenêtre
est cachée). Elle s'installe **quand tu quittes Atlas Editor**, ou tout de suite avec « Atlas Editor x.y.z ·
Redémarrer » dans la barre d'état :
- sous Windows, les .exe en place sont renommés en `.old`, effacés au lancement suivant ;
- sous macOS, le paquet `Atlas Editor.app` est remplacé.

La nouvelle version attend que l'ancienne ait rendu ses projets (`--wait-pid`), et les sessions
coupées reprennent leur conversation. Réglages › Projet › Mises à jour montre la version, l'état
et « Vérifier maintenant ». Seules les versions installées se mettent à jour, les builds de
développement jamais. Le dépôt des releases est celui où le workflow tourne (`ZYVRO_UPDATE_REPO`,
au build). Le dépôt est public : les runners de GitHub Actions sont gratuits (une release prend environ
20 minutes sous Windows et 25 sous macOS).

Vérifié par compilation croisée depuis Windows (`cargo check --target aarch64-apple-darwin` et
`x86_64-apple-darwin`), puis compilé en entier sur le runner macOS de GitHub pour les deux
architectures.

## Comment le travail circule

Le travail se mène intention par intention, chacune dans son **fil** : une conversation entre toi
et le manager, où arrivent aussi le plan, les questions et le résultat. Tu dis ce que tu veux et
tu tranches ; le reste suit les **réglages du projet** au lieu de te poser des questions.

1. **Tu écris une intention** (« Nouvelle intention », Ctrl N, ou `zyvro_intent_submit`) : c'est le
   premier message du fil.
2. **Le manager répond dans le fil** (en lecture seule ; au choix dans les Réglages : Codex CLI sur
   ton forfait ChatGPT, par défaut, ou Claude Code sur ton abonnement Claude). Il
   reçoit le fil, les tâches de l'intention, la **carte du projet** (voir plus bas) et le savoir qui
   s'applique. S'il lui manque un choix qui te revient, il te pose la question (réponses en un
   clic) et termine son tour : ta réponse rejoint le fil et il reprend. Sinon il **propose un plan**
   (`zyvro_plan_commit`) : tâches, briefs, rôles, budgets en jetons, dépendances. Son dernier
   message est sa réponse dans le fil.
3. **Tu lances le plan** (« Lancer le plan », ou `zyvro_plan_launch`), ou tu lui écris pour
   l'ajuster : tant qu'il n'est pas lancé, un nouveau plan remplace les tâches proposées. Tu peux
   lui écrire à tout moment (`zyvro_intent_message`) ; sur une intention lancée, il propose les
   tâches à ajouter, que tu lances à leur tour.
4. **Les sessions** (Claude Code) prennent les tâches lancées dont les dépendances sont
   satisfaites, chacune sur sa branche `zyvro/T-n`, dans un **emplacement de travail** (voir
   plus bas).
   Elles rendent compte par les outils Atlas Editor, enregistrent ce qu'elles apprennent dans le savoir,
   committent sur leur branche puis passent la tâche en revue avec un compte rendu. Une question
   qui te revient, ou une commande hors de ce qui leur est accordé, t'arrive dans le fil de
   l'intention ; la session attend ta réponse (jusqu'à 24 h).
5. **Atlas Editor vérifie** : il lance lui-même les commandes du projet (build, tests, format) sur le
   dernier commit de la branche, dans l'emplacement de la tâche, une à la fois, 30 minutes au plus
   chacune. Si l'emplacement a des modifications non commitées ou si une vérification échoue, la
   session reprend avec la fin de la sortie ; au second échec, c'est à toi de trancher. La sortie
   complète est dans `.zyvro/logs/checks-T-n-….log`.
6. **Un second agent relit** : un relecteur, au choix dans les Réglages (Codex sur ton forfait
   ChatGPT par défaut, ou Claude Code sur ton abonnement Claude, avec un autre modèle que la
   session ; en lecture seule dans l'emplacement de la tâche), reçoit le brief, le compte rendu et le diff, puis
   rend son verdict avec `zyvro_review_submit`. S'il trouve de vrais problèmes, la session reprend
   avec ses remarques (fichier, ligne, gravité) sans te déranger. Après deux tours sans accord,
   c'est à toi de trancher.
7. **Atlas Editor fusionne les tâches vertes** : vérifications passées et relecture approuvée, la branche
   est fusionnée dans **la branche d'Atlas Editor** (voir plus bas ; `--no-ff`, un commit « Fusionne T-n :
   … »), qui est vérifiée (« Après fusion », plus bas) ; puis la branche de la tâche est supprimée,
   l'emplacement libéré avec ses builds pour la tâche suivante, et ta branche suit. Un premier
   conflit est confié d'office à la session, qui intègre la branche d'Atlas Editor ; au second, c'est à
   toi. Sans relecture (coupée,
   ou Codex en pause), ou si tu coupes la fusion automatique dans les Réglages
   (`zyvro_policy_set`), la tâche t'attend dans une « Revue à faire » : son compte rendu, l'ampleur
   du changement, les vérifications, chaque tour de relecture et le diff.
   - **Approuver (A)** : Atlas Editor fusionne comme ci-dessus.
   - **Demander des changements (C)** : tu écris ton retour, la session reprend sa conversation
     avec lui sur sa branche, puis repasse la tâche en revue (relue à nouveau).
8. **Tu valides la livraison** : quand toutes les tâches de l'intention sont fusionnées, une
   décision « Livraison » résume ce que chaque session a fait, le savoir ajouté, tes décisions et le
   coût. « Valider » clôt l'intention ; pour une suite, écris au manager dans le fil.
9. **Tu peux revenir sur une intention entière** (« Revenir sur l'intention », dans la livraison ou
   l'en-tête du fil, après confirmation) : ses fusions encore en vigueur sont annulées dans la
   branche d'Atlas Editor, en un seul commit « Annule l'intention I-n : … », sous le verrou des
   fusions, et ta branche suit ; ses agents s'arrêtent, elle est abandonnée, et le fil dit ce qui a été annulé. Une
   tâche refusionnée après une annulation n'est défaite qu'une fois. Son travail reste dans
   l'historique Git.

**La feuille de route.** Les jalons du projet (`R-1`, `R-2`…), rangés en **Maintenant**,
**Ensuite** et **Plus tard**. Un jalon est ce qu'une intention livre en entier, pas une tâche :
un **objectif**, un **périmètre** (ce qui est dedans, ce qui reste dehors), des **critères de
sortie** vérifiables et les jalons dont il **dépend**. Tu les écris ; le manager peut en proposer
(`zyvro_roadmap_add`), que tu gardes ou écartes d'un clic, et « Importer ROADMAP.md » lui confie
la roadmap déjà écrite dans le dépôt : il en propose les jalons, puis une tâche qui supprime les
fichiers, pour qu'il n'y ait qu'une feuille de route.

- **Lancer un jalon** en fait une intention dont il est le contrat. Le manager planifie pour
  atteindre tous ses critères, en plusieurs vagues s'il le faut (les suivantes partent seules).
- **Au bilan**, il constate chaque critère, atteint ou non, avec ce qui le montre
  (`zyvro_roadmap_update`, `checks`). S'il en manque, il planifie la suite au lieu de livrer ;
  s'il ne l'a pas fait, Atlas Editor le relance une fois. Seule une décision qui te revient l'arrête
  (une question, réponse en un clic).
- **La livraison coche les critères.** Tous atteints : « Valider » clôt l'intention et dit le
  jalon atteint. Sinon : « Continuer le jalon » (le manager reprend) ou « Valider quand même »
  (le jalon reste ouvert, à reprendre).
- **Les dépendances tiennent** : un jalon ne se lance, ni d'un clic ni seul, qu'une fois atteints
  ceux dont il dépend (« Après R-2 »).
- **Elle reste à toi** : le manager ne réécrit, ne range ni n'écarte que ses propres propositions
  encore en attente. Les sessions savent, en une ligne, quel jalon sert leur tâche.
- **Enchaîner la feuille de route** (Réglages, coupé par défaut, `chain_roadmap`) : quand plus
  aucune intention n'est en cours, Atlas Editor ouvre celle du premier jalon de « Maintenant » jamais
  commencé et dont les dépendances sont atteintes ; tu lances son plan, comme toujours. Un jalon
  déjà commencé, même abandonné, ne se rouvre jamais seul.

Essayé le 2 décembre 2026 sur un petit dépôt Node, manager Claude (Sonnet) : le jalon « Calcul de
base » (mul testée ; div testée, division par zéro refusée) a été planifié en une tâche, livré par
une session Haiku ; au bilan, le manager a coché les deux critères avec leur preuve (le test
échoue sans la garde, passe avec), la livraison est arrivée complète, et la valider a marqué le
jalon atteint.

Essayé le 1er décembre 2026 sur un petit dépôt Node, avec Codex seul (aucune session Claude) :
« Ajoute une licence au projet. » Le manager a écrit la carte, demandé quelle licence (réponse en
un clic, gardée comme décision), puis le titulaire ; la réponse écrite librement dans le fil a
clos sa question restée ouverte, et il a proposé un plan d'une tâche. Redemandé en deux tâches, le
nouveau plan a remplacé l'ancien (sa décision close d'elle-même) ; lancé, puis fusionné, il a donné
une livraison avec le compte rendu de chaque tâche et la décision prise. Quatre tours du manager,
167 s et environ 126 k jetons hors cache en tout.

Une session ne peut pas valider elle-même sa revue, son approbation ou sa fusion : ces barrières
passent par le relecteur, par toi ou par Atlas Editor, et jamais l'auteur d'une tâche ne la relit. Une
fois les vérifications acceptées, elle ne déclare plus non plus build, tests ou format : Atlas Editor les
constate. Toute nouvelle session sur une tâche remet ces barrières à zéro.

**Les commandes de vérification** : au premier démarrage sur un dépôt, Atlas Editor devine celles du
projet (Cargo, npm/pnpm/yarn, Go, pytest et ruff), les adopte et te le dit dans le fil « Atelier » ;
les sessions peuvent aussi les lancer sans demander. Elles exécutent le code écrit par les
sessions : tu les changes ou les retires dans les Réglages (ou par `zyvro_checks_set`, réservé à
l'humain).

Dans un workspace Rust, une commande peut se limiter à ce que la tâche a touché : `{packages}` y
devient `-p a -p b` (les crates dont un fichier a changé, d'après leurs manifestes sur la branche),
`--workspace` si `Cargo.toml`, `Cargo.lock` ou `.cargo/` ont changé, et la commande n'est pas
lancée si aucune crate n'est touchée (« rien à vérifier »). Atlas Editor le propose de lui-même pour un
workspace (`cargo test {packages}`…) ; pour kage, c'est son propre gate :
`cargo xtask gate {packages}`. Chaque commande a 30 minutes au plus (`ZYVRO_CHECK_TIMEOUT`).

**La branche d'Atlas Editor.** Atlas Editor ne travaille jamais dans ton dossier : il fusionne et vérifie sur
sa propre branche, `zyvro/integration`, dans son propre dossier (`.zyvro/worktrees/integration`,
avec son `target/`), créée depuis ta branche à la première fusion. Les nouvelles tâches en
partent : elles voient le travail déjà fusionné. Ta branche (celle de ton dossier, `main` par
exemple) la suit par avance rapide, après chaque fusion vérifiée et toutes les 30 secondes, **quand
ton dossier n'a pas de modifications non commitées** ; sinon elle attend, et l'Atelier le dit
(« 2 commits d'Atlas Editor attendent… », avec « Suivre maintenant »), comme la barre latérale
(« main · 2 en attente »). Ce que tu commites de ton côté est intégré à la branche d'Atlas Editor avant
(un commit « Intègre main » si vos deux côtés ont avancé) ; si vous modifiez les mêmes lignes,
Atlas Editor te le dit et ne force rien. Ta branche ne reçoit ainsi que du travail vérifié. Sur une
machine où Git n'a pas d'identité (ni `user.name` ni `user.email`), les commits d'Atlas Editor et de
ses sessions prennent celle du dernier commit du projet, plutôt que d'échouer selon la façon dont
Atlas Editor a été lancé.

Essayé sur le dépôt d'essai, Codex seul : avec une modification non commitée dans le dossier, une
tâche a été vérifiée, relue, fusionnée sur la branche d'Atlas Editor et livrée, sans que le dossier soit
touché ; la modification retirée, `main` a suivi (« main a suivi la branche d'Atlas Editor : 2 commits
de plus »).

**Le dépôt distant et la CI.** Quand toutes les tâches d'une intention sont fusionnées et
vérifiées, Atlas Editor pousse sa branche vers l'amont de ta branche (`origin/main`), sans attendre que
ton dossier soit propre ; ce que l'amont a reçu d'ailleurs (une PR fusionnée sur GitHub, un push
d'une autre machine) est intégré d'abord (« Intègre origin/main »), et si ça modifie les mêmes
lignes, rien ne part et la livraison le dit. Sur GitHub, Atlas Editor suit ensuite les workflows lancés
pour ce commit avec le GitHub CLI déjà connecté (`gh run list --commit`, toutes les 20 s, jusqu'à
3 h) : « La CI tourne… » puis « CI réussie » ou les jobs en échec arrivent dans le fil, avec leurs
liens. Le résultat (adresses des runs, jobs en échec, fin de leur journal) entre dans le **bilan**
du manager, qui le cite comme preuve d'un critère de jalon ou planifie la correction, puis dans la
livraison (« Dépôt distant »). Le manager sait que Git est l'affaire d'Atlas Editor : il ne demande plus
à l'humain de pousser ni l'adresse d'un run. Sur AGE, avant cela, l'humain poussait à la main
après chaque intention et le manager lui a réclamé quatre fois l'URL d'un run. Réglage « Pousser
et suivre la CI » (oui ; sans amont configuré, rien ne part). `ci_probe` lit la CI d'un commit
déjà poussé, `publish_live` rejoue une fin d'intention sur un dépôt jetable avec un amont local.

**Après fusion.** Une commande à part (« Après fusion » dans les Réglages) se lance sur la branche
d'Atlas Editor, dans son dossier, après chaque fusion : pour kage, `cargo xtask gate --workspace`, comme
le veut son guide. Les fusions attendent leur tour ; la branche de la tâche n'est nettoyée, et ta
branche ne suit, qu'une fois la branche d'Atlas Editor vérifiée ; l'intention n'est livrée qu'après.
Une vérification interrompue (Atlas Editor fermé pendant qu'elle tournait) est retrouvée au démarrage
suivant, d'après Git : toute fusion « Fusionne T-n » que ta branche n'a pas et qu'aucune
vérification n'a couverte est revérifiée avant que quoi que ce soit ne suive. Si elle ne passe plus, Atlas Editor annule la
fusion d'office, tout de suite et avant toute autre fusion (`git revert -m 1`, un commit « Annule
la fusion de T-n… ») : la tâche repart à sa session, sur sa branche intacte, avec la recette —
intégrer la branche d'Atlas Editor, annuler l'annulation (`git revert`), corriger, repasser en revue.
Sans ce détour, refusionner la branche ne ramènerait pas le travail annulé. Ta branche, elle, n'a
jamais reçu la fusion cassée. Si la même tâche casse encore la branche d'Atlas Editor, une décision
t'arrive avec la fin de la sortie, et aucune autre fusion n'est faite en attendant :

- **Revenir sur la fusion (R)** : comme ci-dessus.
- **Je m'en occupe (K)** : la fusion reste, tu répares toi-même ; la branche est nettoyée.

Essayé sur le dépôt d'essai : une fusion qui passe (vérification réussie, branche nettoyée), puis
une branche qui réussit ses propres tests mais casse la branche principale une fois fusionnée :
décision, annulation (`main` repasse), tâche de nouveau prête sur sa branche.

**Des tâches qui ne se marchent pas dessus** : le plan dit, pour chaque tâche, ce qu'elle
modifiera (`touches` : « crates/kage_i18n », « Cargo.lock » si elle ajoute une dépendance). Atlas Editor
ne fait pas travailler en même temps deux tâches qui touchent les mêmes chemins (un dossier
recouvre ce qu'il contient), même d'intentions différentes : leurs branches entreraient en
conflit à la fusion. La seconde attend la fusion de la première ; son fil le dit (« après T-3,
mêmes fichiers »), et la décision « Plan à lancer » montre ce que chaque tâche touche. Une tâche
déjà commencée reprend toujours ; une tâche qui ne déclare rien ne retient personne. La session
reçoit ses chemins, et dit dans son compte rendu si elle a dû en sortir. Essayé : pour « Kelvin
+ README », le manager a proposé deux tâches disjointes (`index.js`, `test.js` / `README.md`).

**Les emplacements de travail** : des worktrees gardés d'une tâche à l'autre
(`.zyvro/worktrees/slot-1`, `slot-2`…, une de plus que de sessions ; `ZYVRO_SLOTS`). Une nouvelle
tâche s'installe dans un emplacement libre, remis propre et placé sur la branche d'Atlas Editor à
jour, mais qui garde ce que Git ignore : `target/`, `node_modules/`. Le chemin ne change pas, ce
que Cargo exige pour réutiliser ses builds incrémentaux : seul ce que la tâche change est
recompilé. Une tâche garde son emplacement jusqu'à sa fusion (sa session y reprend sa
conversation) ; il est libéré par la fusion ou l'abandon de l'intention. Quand tous sont pris, les
tâches suivantes attendent. Chaque emplacement garde ses builds sur le disque : sur un gros
workspace Rust, compte la taille d'un `target/` de développement par emplacement.

Mesuré avec `cargo run --release -p zyvro-engine --example slot_bench -- <dossier vide>` (un
workspace généré : une grosse crate, une petite qui en dépend ; deux tâches qui ne touchent que la
petite ; sans sccache) : la seconde tâche build en 0,4 s dans le même emplacement, contre 5,0 s
dans un worktree neuf comme avant, qui recompile tout.

Accordé d'office aux sessions : les modifications de fichiers dans leur emplacement, Git en lecture,
en commit et en fusion, les outils Atlas Editor, les vérifications du projet, les commandes de la même
chaîne d'outils (pour Cargo : `cargo test`, `check`, `build`, `clippy`, `fmt`… — rien de plus que
ce que les vérifications font déjà), les commandes qui ne font que lire (`cat`, `ls`, `grep`,
`tail`, `Get-Content`…) et les commandes autorisées dans les Réglages. Sur kage, sans cela,
chaque session demandait l'humain pour `cargo test -p …` et pour lire un fichier. La réponse
à une demande est un seul bloc de texte : Claude Code 2.1.334 refuse toute autre forme, et
chaque commande soumise à permission échouait. « Pour la session » accorde un outil pour toute la tâche ; « Toujours dans ce
projet (T) » ajoute le début de la commande (« cargo clippy », « npm run ») aux réglages, et plus
aucune session ne le demande (refusé pour une commande qui en enchaîne plusieurs). Une nouvelle
demande d'une session remplace celles qu'elle a abandonnées.

Sessions autonomes (par défaut), Atlas Editor répond seul à toutes leurs demandes et ne t'en pose aucune
(sur AGE, l'humain répondait « Pour la session » sans lire) : il refuse ce qu'une session n'a
jamais à faire — publier (`git push`, ouvrir ou fusionner une PR, lancer un workflow : c'est Atlas Editor
qui pousse et suit la CI), exécuter un script téléchargé, arrêter des programmes (ton Atlas Editor en est
un), toucher au système ou changer un remote ou la configuration Git — et la session reçoit
pourquoi ; il accorde le reste (installer, écrire hors de l'emplacement). Chaque réponse laisse une
trace dans « Maintenant » (« t-3 : refusé « git push » (publie hors de la machine) »). Réglage
coupé, chaque demande te revient comme avant. Lire le dépôt distant
(`git remote -v`, `gh repo view`, `gh run list`) n'est pas publier. Un chemin d'emplacement se
reconnaît sous toutes ses formes : Windows, Git Bash (`/d/…`), WSL (`/mnt/d/…`), `$env:TEMP` ; les
options de `cmd` (`//c`, `/E:ON`) et les caractères échappés (`\$x`, `\r`) ne sont pas des
chemins. Sur AGE, les onze demandes posées les 2 et 3 décembre étaient toutes du travail dans
l'emplacement ; elles servent de test (`the_age_requests_needed_no_one`).

Si quelque chose bloque, Atlas Editor pose la question lui-même : manager qui n'a pas pu répondre
(« Relancer / Abandonner »), session en échec (« Relancer / Laisser »), budget atteint
(« +50 % et continuer / Arrêter » ; la session reprend sa conversation là où elle en était). Ce
qu'il fait seul (vérifications adoptées, pause d'un abonnement) est noté dans le fil « Atelier ». Une tâche
prête qui ne démarre pas le dit dans son fil, avec la raison (Claude en pause à 96 % jusqu'à sa
réinitialisation, agents suspendus…) et quoi faire (« Continuer jusqu'à la limite », Réglages) ;
la barre latérale l'écrit aussi (« en pause : Claude à 96 % »), et sa revue dit « Pas encore
commencée » plutôt qu'un diff absent.

### Coûts et limites des abonnements

Chaque lancement d'agent est compté dans le journal : jetons (entrée, sortie, cache écrit, cache
relu), durée, modèle, et le coût au prix public de l'API quand la CLI le donne (Claude Code le
donne, même sur abonnement). Rien n'est estimé : ce sont les chiffres des CLI. Le budget d'une
tâche se compte en jetons hors relectures de cache, corrigé par le résultat final de la session
(le flux de Claude Code sous-compte les jetons de sortie).

Claude Code rapporte aussi, à chaque session, l'état des limites de l'abonnement (par exemple la
limite de la semaine à 95 %, réinitialisée vendredi à 9 h). Atlas Editor s'en sert :

- à partir de 80 %, le manager en est informé et découpe plus court ;
- au seuil des Réglages (95 % par défaut), Atlas Editor ne lance plus de session et te le dit une fois
  dans le fil « Atelier » ; les sessions en cours continuent. Monte le seuil à 100 % pour aller
  jusqu'à la limite, baisse-le pour garder une réserve à ton propre usage ;
- limite atteinte : plus aucune session jusqu'à la réinitialisation, et une session arrêtée par
  la limite repart d'elle-même ensuite, sans être comptée en échec.

Codex ne rapporte pas ses limites en mode `exec`. Atlas Editor les demande à son app-server
(`codex app-server`, requête `account/rateLimits/read`) : au démarrage, après chaque lancement
du manager ou du relecteur, et à la demande (« Relire Codex » dans Coûts). Une lecture prend
environ une seconde et ne consomme rien ; seule une limite qui a changé est journalisée. Les
mêmes règles s'appliquent au forfait ChatGPT : au seuil, plus de manager ni de relecteur, et tu
relis les tâches sans lui.

Essayé de bout en bout le 1er décembre 2026 sur un petit dépôt : quatre intentions découpées
par Codex (30 à 70 s chacune), des sessions Claude Code committant sur leur branche (13 à 25 k
jetons hors cache chacune), des permissions shell traitées dans Needs you, quatre revues
approuvées et fusionnées dans `main`, une fusion bloquée par une modification non commitée puis
réessayée, et une demande de changements reprise par la session (4 k jetons pour la reprise).
Le même jour, avec la limite hebdomadaire Claude réellement à 95 % : une intention découpée par
Codex (45 k jetons hors cache, 1 min, enregistrés), puis la question de quota posée au lieu de
lancer la session ; « Attendre » a tenu, y compris après un redémarrage d'Atlas Editor.
Puis la relecture croisée, sur une branche volontairement fautive (une ligne de trop, un autre
fichier modifié malgré le brief) : le relecteur Codex a relevé les deux écarts en 44 s (31 k
jetons hors cache) et renvoyé la tâche à sa session ; la version corrigée a été approuvée au
second tour, et la décision « Revue à faire » est arrivée avec son avis.
Puis les vérifications, avec un test `npm test` exigeant une seule ligne dans NOTES.md : Atlas Editor a
proposé la commande, l'a lancée une fois acceptée (0,6 s), a renvoyé la version fautive à sa
session avec la sortie du test, t'a passé la main au second échec, puis a laissé la version
corrigée aller au relecteur Codex, qui l'a approuvée.

### Sans toi : budget, chien de garde, rapport, pilote

Atlas Editor est fait pour travailler des heures pendant que tu fais autre chose, une nuit
entière s'il le faut, sans dépenser ta semaine ni tourner en rond.

**Ce que vaut 1 % de ta semaine.** Les CLI donnent des jetons, les abonnements des pourcentages.
Atlas Editor mesure le lien : entre deux observations de la limite hebdomadaire, elle a monté de
tant de points pendant que ses lancements consommaient tant de jetons. Il compte les jetons hors
relectures de cache, pondérés par le modèle (Haiku 0,05, Sonnet 1, Opus 2, Fable 4, Codex 1). Il ne
croit une mesure qu'après une montée d'au moins 3 points, et garde la meilleure, toutes fenêtres
et projets ouverts confondus. Ce qui consomme ailleurs (un autre projet, Claude Code à la main)
ne peut que faire paraître le travail plus cher. Mesuré le 3 décembre 2026 sur un abonnement
Max : 1 % de la semaine vaut environ 1,1 M de jetons de Sonnet. Codex se mesure de la même façon
dans sa propre fenêtre (30 jours sur le forfait « go » : environ 75 k jetons le point). Avant la
première mesure, ces valeurs servent d'estimation, signalée comme grossière.

**Le budget d'une intention.** Chaque nouvelle intention reçoit un plafond en part de la semaine
Claude (10 % par défaut, Réglages › Agents ; « Aucun » s'en passe). Une puce de l'en-tête du fil
montre où elle en est (« 1,2 % / 10 % », orange dès 80 %, rouge au plafond), et son menu change
le plafond. Le plafond compte tout ce que l'intention fait tourner : manager, sessions et
relectures, y compris ce que les agents en cours ont consommé sans l'avoir encore rapporté.

- **Avant le lancement**, la carte du plan donne une estimation (« ≈ 0,4 % de ta semaine
  Claude »). Atlas Editor la calcule lui-même : le budget de chaque tâche, ramené à ce que les
  sessions du projet en consomment vraiment (15 à 25 % sur les premiers projets, 30 % tant que ce
  n'est pas mesuré), au poids de son modèle, plus une relecture par tâche et quatre tours de
  manager. Un plan qui passerait le plafond le dit en orange.
- **À 80 %**, une note dans « Maintenant ». Le manager connaît aussi le budget de l'intention et
  découpe en conséquence.
- **Au plafond**, plus aucune session ne part pour elle et la décision « Plafond atteint » te
  fait le point, sans appeler le manager (ce serait consommer encore) : ce qui est fusionné, ce
  qui reste, ce qui a été consommé. Tu choisis :
  - « Relever à 15 % » (de moitié) : les sessions reprennent ;
  - « Livrer ce qui est fait » : les tâches restantes sont closes, le bilan et la livraison
    suivent ;
  - « Abandonner l'intention ».
- **Au-delà de 115 %**, ses sessions en cours sont arrêtées. Elles reprendront leur
  conversation si tu relèves le plafond.

Une intention d'avant les budgets n'a pas de plafond, sauf si tu lui en donnes un.

**Le chien de garde.** Toujours actif, il vérifie toutes les 30 s ce qui ne avance plus :

| Ce qu'il voit | Seuil | Ce qu'il fait |
| --- | --- | --- |
| Une session qui n'écrit plus rien (la sortie de l'agent fait foi : un build long n'est pas du silence) | 45 min | Arrêtée, retenue, décision « Chien de garde » : relancer (conversation neuve), clore, laisser |
| Une session au travail depuis trop longtemps | 3 h | Pareil |
| Un manager muet | 20 min | Arrêté, décision : le relancer depuis sa dernière réponse, ou abandonner |
| Un relecteur muet | 30 min | Arrêté ; tu relis sans lui |
| Une tâche relancée encore et encore depuis ta dernière réponse (retours, vérifications, limite) | 6 sessions | Retenue, décision |
| Un plan qui refait une tâche déjà fusionnée (même titre), ou le 5e plan d'affilée sans geste de ta part | — | Il ne part plus seul : il attend que tu le lances (la carte dit « Déjà fait ? ») |

Chaque intervention est notée dans « Maintenant ». `ZYVRO_WATCHDOG_SILENCE` (en secondes) règle le
silence de tous les agents, pour les essais.

**Le rapport du retour.** Atlas Editor retient la dernière fois que tu as eu chaque projet sous
les yeux : fenêtre au premier plan, clavier ou souris touchés depuis moins de 5 min. Ce moment
est gardé dans `projects.json`. Quand tu reviens après au moins 30 min et que des choses se sont
passées, « Maintenant » s'ouvre sur **« Pendant ton absence »** (de 23:10 à 8:02) :

- les intentions livrées à valider et les jalons atteints ;
- les tâches fusionnées et les pushes avec leur CI ;
- les arrêts (échecs, plafonds, chien de garde) ;
- ce qui t'attend ;
- ce que ça a coûté en part de ta semaine, et les intentions les plus chères.

Un clic mène au fil, « Vu » le referme. Les agents lisent le même rapport par `zyvro_report`.

**La suite de la feuille de route.** « Proposer la suite », dans la Feuille de route, demande au manager les prochains jalons d'après le dépôt, sa carte et ce qui est livré (sur une feuille de route vide, il en propose une entière). Quand une intention livre le dernier jalon ouvert de « Maintenant » et « Ensuite », le manager propose la suite dans le même tour que son bilan, sans lancement de plus. Ses propositions attendent ton « Garder » ou ton « Écarter ».

**Le pilote automatique.** « Pilote automatique », dans la Feuille de route, lance le pilote avec
un budget (5, 10, 15 ou 25 % de la semaine Claude, pour tout le projet) et une heure d'arrêt
facultative (7, 8 ou 9 h). Tant qu'il tourne :

- quand plus rien n'est en cours, il ouvre l'intention du premier jalon de « Maintenant » jamais
  commencé dont les dépendances sont atteintes ;
- il lance son plan si l'estimation tient sous le plafond de l'intention et dans ce qui reste de
  son budget ; sinon le plan t'attend, et le rapport le dit ;
- une intention livrée dont le jalon remplit tous ses critères ne retient plus la suite : son
  jalon compte comme atteint pour ceux qui en dépendent. Il ne valide rien à ta place : la
  livraison t'attend, et tu peux encore l'annuler ;
- le manager sait que tu es absent : il ne te pose une question que si elle bloque vraiment ;
  sinon il choisit l'option la plus prudente et réversible, et le dit.

Il s'arrête à son budget, à l'heure dite, ou quand plus aucun jalon n'est prêt (il dit alors quoi faire : monter un jalon de « Plus tard », garder les propositions du manager). Il ne part pas s'il n'aurait rien à faire. Les intentions
en cours continuent alors sous leur propre plafond. La barre d'état montre « Pilote · 6 % /
15 % » ; un clic mène à la Feuille de route, où « Arrêter » le coupe.

## Architecture

```
crates/
  zyvro-core/    Le domaine, sans interface ni entrée-sortie : intentions, tâches, décisions,
                 savoir, journal d'événements, et les outils typés qui les manipulent.
  zyvro-engine/  Le moteur d'un projet : journal sur disque, état en mémoire, serveur MCP local,
                 orchestrateur des agents. Binaire `atlas-editor-serve` : le serveur MCP seul.
  zyvro-app/     Binaire `zyvro` : l'interface native (GPUI), branchée sur le moteur.
design/zds.css   Design system Atlas Editor d'origine (référence des tokens).
```

### Le journal

Tout ce qui arrive dans un projet est un événement, ajouté à la fin de
`.zyvro/events.jsonl` (une ligne JSON par événement) et synchronisé sur disque avant d'être
visible. Rien n'est réécrit : l'état se reconstruit en rejouant le fichier. Une ligne tronquée
par un arrêt brutal est ignorée sans abîmer la suite. Un verrou empêche deux instances d'écrire
dans le même projet. Atlas Editor y consigne aussi ce qu'il constate lui-même, hors de tout outil : la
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

**L'histoire du projet.** Ce qu'on veut en relire ne part pas avec l'archivage : chaque intention
garde un « chapitre » court (titre, statut, livrée quand, ses tâches et le résumé que chaque
session a rendu, ce qu'elle a coûté, manager et relectures compris). Les 2 000 derniers chapitres
clos restent en mémoire ; les plus anciens ne sont plus que dans le journal. Ouvrir une intention
archivée relit son fil complet depuis le journal, hors du thread de l'interface : seuls ses
événements (plan, tâches, décisions, vérifications, relectures, lancements) sont décodés, le
reste est survolé. Le fil s'affiche en lecture seule, ses revues aussi ; une tâche fusionnée
montre ce que sa fusion a apporté.

Mesuré sur un journal fabriqué de deux ans de travail intensif (15 000 tâches passées chacune par
session, permission, vérifications, relecture, revue et fusion ; 287 000 événements, 107 Mo) :
ouverture en 0,46 s, **+4 Mo** de mémoire au lieu de +88 Mo sans archivage. Avec l'histoire
(5 000 intentions livrées, 2 000 chapitres gardés) et 1 667 entrées de savoir : 0,51 s, +7 Mo.
Le banc d'essai :
`cargo run --release -p zyvro-engine --example journal_bench -- <dossier> [tâches]`.

**La carte du projet.** Un texte court (6 000 caractères au plus) qui dit où vivent les choses,
comment on construit et teste, et les conventions qui comptent. Atlas Editor la donne d'office au manager
et à chaque session ; le manager l'écrit après sa première exploration, et les agents la
réécrivent quand leur travail la rend fausse (`zyvro_project_map_update`, versionnée). Une
session qui a travaillé dans une zone dont la carte ne dit rien (« crates/kage_vfs », ni par son
chemin ni par son nom) se voit refuser sa review tant qu'elle ne l'y a pas ajoutée : la
correction se fait dans le même tour, presque sans frais, et sa consigne l'annonce dès le
départ. Les fichiers à la racine ne comptent pas, et une carte presque pleine (80 % de sa
taille) n'exige plus rien, pour ne jamais coincer une session. Sans cette règle, les trois
sessions de I-3 sur kage ont laissé la carte à sa version 2. Essayé sur
le dépôt d'Atlas Editor : la première intention (sans carte) a coûté au manager 40 k jetons hors cache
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
| `zyvro_intent_submit`     | humain, manager ; Atlas Editor pour une étape | Donne une intention, premier message de son fil ; `milestone` la rattache à une étape |
| `zyvro_intent_message`    | humain, manager          | Écrit dans le fil ; un message de l'humain est remis au manager |
| `zyvro_intent_update`     | humain, manager, Atlas Editor   | Clôt, abandonne ou rouvre une intention, la renomme, la rattache à une étape (`milestone`) |
| `zyvro_plan_commit`       | manager                  | Propose un plan (dépendances, rôles, budgets, chemins touchés ; cycles et budgets écrits en milliers refusés) ; remplace les tâches proposées, et celles qu'il nomme (`replaces`) tant qu'aucune session ne les a prises |
| `zyvro_plan_launch`       | humain, Atlas Editor sur ta réponse | Lance les tâches proposées d'une intention            |
| `zyvro_policy_set`        | humain                   | Réglages : fusion automatique, seuil d'usage, plafond des nouvelles intentions (`intent_cap`), commandes autorisées |
| `zyvro_intent_budget`     | humain, Atlas Editor     | Plafond d'une intention en % de la semaine Claude (0 : sans plafond) ; lève un plafond atteint |
| `zyvro_autopilot`         | humain (départ) ; humain, Atlas Editor (arrêt) | Lance (`budget`, `until`) ou arrête le pilote automatique |
| `zyvro_report`            | tous                     | Ce qui s'est passé ces dernières heures : livré, fusionné, poussé, arrêts, attentes, coût |
| `zyvro_task_update`       | agents, manager, humain  | Étape, barrières, consommation, activité, exception       |
| `zyvro_ask_human`         | agents, manager, Atlas Editor   | Crée une décision, rattachée à son intention              |
| `zyvro_decision_wait`     | tous                     | Attend la réponse (jusqu'à 10 min)                        |
| `zyvro_decision_resolve`  | humain, Atlas Editor ; manager pour les permissions | Répond ; une réponse humaine à une question devient du savoir |
| `zyvro_permission_request`| sessions (automatique)   | Outil de permission de Claude Code : la demande devient une décision |
| `zyvro_knowledge_record` / `_search` | tous (décisions : humain) | Enregistre (doublons refusés) et cherche, par pertinence, dans le savoir du projet |
| `zyvro_knowledge_update` / `_retire` | tous ; ce qui vient de l'humain : lui seul | Corrige ou retire une entrée du savoir |
| `zyvro_costs`             | tous                     | Jetons consommés (jour, 7 et 30 jours, par tâche), limites des abonnements, et chaque intention ouverte en part de la semaine avec son plafond |
| `zyvro_roadmap`           | tous                     | La feuille de route : jalons par horizon, contrat, critères cochés, dépendances, intentions |
| `zyvro_roadmap_add`       | humain ; manager (proposé) | Ajoute un jalon : objectif, périmètre, critères de sortie, dépendances (doublons et cycles refusés) |
| `zyvro_roadmap_update`    | humain ; manager (critères constatés, ses propositions) ; Atlas Editor (atteint, à la validation) | Constate les critères ; réécrit, range, garde, écarte, rouvre un jalon |
| `zyvro_review_submit`     | relecteur (jamais l'auteur) | Rend la relecture croisée demandée : verdict, résumé, points précis |
| `zyvro_checks_set`        | humain, Atlas Editor (adoption) | Commandes de vérification du projet (build, tests, format) |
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
| Atlas Editor (GPUI + moteur + serveur MCP)            | 1         | 60 Mo              | 90 Mo          |
| Une session Claude Code, au repos              | 1         | 220 Mo             | 470 Mo         |
| Codex CLI (`codex exec`), au repos             | 1         | 33 Mo              | 16 Mo          |

Au travail (I-3 sur kage, 2 décembre, arbre de processus d'Atlas Editor) : Atlas Editor 15 Mo, une session
Claude 230 à 300 Mo ; le pic, 3 Go, vient des compilations qu'elle lance (17 `rustc` et
l'éditeur de liens, 2,4 Go à eux seuls).

La RAM se joue donc sur les sessions. Ce qui la tient :

- un agent n'existe que le temps de son travail ; le manager s'arrête à la fin de chaque tour ;
- les sessions simultanées sont plafonnées (2 par défaut, de 1 à 6 dans les Réglages), et une
  session de plus ne part que s'il reste environ 2,5 Go de mémoire libre pour elle et ses
  compilations ; sinon elle attend, et si aucune ne peut partir le fil dit pourquoi
  (« mémoire : 1,4 Go libres ») ;
- chaque agent est rattaché à un Job Object Windows : il meurt avec Atlas Editor, même en cas d'arrêt
  brutal, avec ses propres sous-processus ; aucune session ne reste orpheline ;
- les sessions n'ont que le serveur MCP d'Atlas Editor (`--strict-mcp-config`).

## Réglages

Variables d'environnement : `ZYVRO_MAX_SESSIONS` (2), `ZYVRO_SLOTS` (emplacements de travail,
une de plus que de sessions), `ZYVRO_SESSION_MODEL` (`sonnet`), (sans lui, le manager choisit pour chaque tâche un modèle Claude et un effort : Haiku pour le
mécanique, Sonnet pour le courant, Opus pour le difficile ; plafonds dans les Réglages, un cran
d'effort de plus à chaque retour de la tâche), `ZYVRO_MANAGER_MODEL` et
`ZYVRO_REVIEWER_MODEL` (`opus`, quand le manager ou la relecture est Claude Code),
`ZYVRO_AGENTS=off` (aucun lancement au démarrage), `ZYVRO_REVIEW=off` (pas de relecture croisée :
tu relis seul), `ZYVRO_CHECK_TIMEOUT` (minutes par commande de vérification, 30),
`ZYVRO_CODEX`, `ZYVRO_CLAUDE` (chemins des CLI), `ZYVRO_WATCHDOG_SILENCE` (secondes de silence
avant que le chien de garde arrête un agent, pour les essais). La palette propose aussi « Suspendre ou reprendre les agents ». Sans dépôt Git, les
sessions sont désactivées (chaque session a besoin de son emplacement) ; le manager fonctionne.

En build de debug, `atlas-editor` affiche au démarrage l'URL MCP et des jetons (manager, agent, humain),
pour brancher un agent à la main ; `atlas-editor-serve` fait de même sans interface, et avec `--agents`
fait aussi tourner l'orchestrateur (manager, sessions, relectures, fusions).

Les **réglages du projet** sont dans son journal (`zyvro_policy_set`), rangés en onglets dans l'écran (Agents, Autonomie, Git et vérifications, Apparence, Projet) : fusion automatique des
tâches vertes (oui par défaut), seuil d'usage où Atlas Editor arrête de lancer des agents sur un
abonnement (95 %), plafond de chaque nouvelle intention (10 % de la semaine Claude), commandes
que les sessions lancent sans demander, enchaînement des plans (oui) et de la feuille de route
(non), push et suivi de la CI quand une intention est prête (oui).

## L'interface

Une barre latérale et un fil, plutôt qu'une console de supervision :

- **La barre latérale** range les intentions par ce qu'elles attendent : « T'attend » (une
  décision est ouverte dans leur fil : plan à lancer, question, livraison, permission…, avec leur
  nombre), « En cours » (le manager répond, plan proposé, tâches fusionnées et en cours),
  « Terminées ». En haut, « Nouvelle intention » (Ctrl N) et « Maintenant » ; en bas, la Feuille
  de route, la Mémoire, les Coûts et les Réglages. Les fils qui bougent en dernier passent devant ;
  un point bleu marque une réponse du manager pas encore vue, un crayon un brouillon. La loupe
  (Ctrl Maj F) filtre les intentions par un mot ou leur identifiant. À l'ouverture, chaque projet
  rouvre la vue qu'il montrait.
- **Le fil d'une intention** : tes messages et ceux du manager, ses questions (réponses en un
  clic), chaque plan avec ses tâches en direct (proposée, prête, session au travail avec ses
  jetons, vérification et relecture, fusionnée, et le compte rendu de la session), la barre
  « Plan à lancer », la livraison à valider, et les décisions déjà tranchées en une ligne. Le
  manager au travail s'y voit aussi, avec « Arrêter ». En bas, le champ pour lui écrire (Entrée
  envoie, Maj Entrée va à la ligne, Échap quitte le champ sans rien effacer, « / » y revient) ;
  un brouillon reste d'un fil à l'autre, d'un projet à l'autre et d'un lancement à l'autre. Un
  fichier déposé sur le champ s'y joint. « Citer » reprend un message en citation ; l'heure exacte
  s'affiche au survol ; un repère marque chaque nouveau jour. Une suite sur une intention terminée
  rouvre la discussion. Un clic sur une
  tâche ouvre sa revue **à côté du fil**, qui reste lisible (la tâche y est surlignée) : compte
  rendu de la session, où elle en est, brief, vérifications, tours de relecture, diff. Une tâche
  fusionnée montre ce que sa fusion a apporté (le commit « Fusionne T-n », sa branche étant
  supprimée). Un second clic sur la tâche, ou Échap, referme le panneau ; une fenêtre trop étroite
  (moins de 1 180 px au zoom courant) ouvre la revue en plein écran, comme hors d'un fil. Les
  touches affichées répondent à la première décision ouverte du fil.
- **Les notifications** : quand la fenêtre n'est pas sous tes yeux (cachée, ou une autre
  application au premier plan), Atlas Editor te prévient par une notification Windows de ce qui vient
  d'arriver pour toi — une décision ouverte (plan à lancer, question, livraison, permission…) ou
  une réponse du manager. Une décision qu'Atlas Editor tranche seul dans la foulée n'est pas signalée ;
  une réponse et une décision du même fil n'en font qu'une ; plusieurs à la fois, une seule
  notification. Un clic dessus ouvre Atlas Editor sur le fil concerné. « Ne pas déranger » (barre
  d'état, palette) les tait. Elles passent par l'icône de la zone de notification : rien à
  installer, rien de plus qui tourne.
- **Maintenant** (G N) : les agents au travail (manager, sessions, relecteurs ; jetons, depuis quand), les
  décisions qui ne relèvent d'aucune intention, et ce qu'Atlas Editor a fait seul (vérifications
  adoptées, pause d'un abonnement, fusion annulée…).
- **La Feuille de route** (G F) : les jalons proposés par le manager (Garder, Écarter), puis
  Maintenant, Ensuite et Plus tard. Chaque jalon montre son objectif, son périmètre, ses critères
  de sortie (cochés au fil des bilans, avec leur preuve), ses dépendances, où il en est (pas
  commencé, après R-2, en cours, livré à valider, à reprendre), ses tâches fusionnées et ses
  intentions (un clic ouvre le fil). On l'ajoute, le réécrit, le range, le lance, le dit atteint
  ou l'écarte ; les atteints sont repliés en bas. Vide, l'écran propose d'en écrire un, d'importer
  la roadmap du dépôt ou de la demander au manager. Dans un fil, une puce dit le jalon servi et
  permet d'en changer ; « Maintenant » montre le prochain jalon qu'Atlas Editor ouvrira si le réglage
  est activé.
- **La Mémoire** (G M), ce qui dure au-delà des intentions, en trois onglets :
  - **Histoire** (d'abord) : quatre chiffres pour tout le projet (intentions livrées, tâches
    fusionnées, jetons et coût, début), puis les intentions livrées, validées, annulées ou
    abandonnées, jour par jour (« Aujourd'hui », « Hier », « lun. 30 nov. »). Chacune dit en
    combien de temps, pour combien, et ce que chaque tâche a fait (la première phrase de son
    résumé) ; un clic ouvre son fil, relu depuis le journal si elle est archivée. La recherche trouve un mot du
    titre, d'une tâche ou d'un résumé, sans accents (« bug », « corrige », « T-40 »).
  - **Savoir** : les décisions de l'humain, conventions, faits, leçons, cherchés comme les agents
    les cherchent. « Ajouter » écrit une entrée ; chaque entrée se corrige ou se retire avec sa
    raison, et garde sa provenance et ses corrections.
  - **Carte** : la carte du dépôt donnée au manager et aux sessions, avec sa version.
- **Les Coûts** : limites des abonnements (jauge grise, orange dès 80 %, rouge dès 90 %, date de
  réinitialisation), consommation du jour, de 7 et 30 jours, histogramme des 14 derniers jours,
  tâches les plus coûteuses, derniers lancements. La barre d'état résume la limite la plus tendue
  de Claude et de Codex, et les jetons du jour.
- **Les Réglages** commencent par « Ce qu'Atlas Editor fait seul » : fusion des tâches vertes (oui, ou
  relire chaque tâche), sessions en même temps (1 à 6, 2 par défaut ; `ZYVRO_MAX_SESSIONS`
  l'impose), pause des agents (80, 90, 95 % ou à la limite), commandes autorisées (un
  clic en retire une). Puis le projet, la façon dont les agents sont lancés, et les vérifications
  du projet (un champ par commande ; « Proposer d'après le dépôt » remplit les champs sans
  enregistrer). Pendant la saisie, les raccourcis à lettres se taisent.

## Garde-fous et gestes du quotidien

- **Rien de destructif par accident.** Abandonner une intention ou annuler ses fusions se confirme,
  à la touche comme au clic. Une touche pressée juste après une réponse ne répond pas à la décision
  suivante. Quitter (Ctrl Q) demande confirmation si des agents travaillent ; fermer la fenêtre les
  laisse travailler en arrière-plan.
- **Arrêter, relancer.** Une tâche s'arrête d'un clic (revue, avancement, Maintenant) et ne repart
  pas seule, même après un redémarrage ; « Relancer », dans sa revue, la reprend. « Tout arrêter »
  suspend les lancements et arrête les agents au travail ; la pause tient après un redémarrage et
  se voit dans la barre d'état. « Livrer ce qui est fait » (menu du fil) clôt une intention à moitié
  faite. Une intention abandonnée arrête vraiment ses agents.
- **Savoir pourquoi ça attend.** Une tâche prête dit ce qui la retient (dépendance, même zone
  qu'une autre, plafond, pause, échec) ; le manager en attente dit pourquoi ; « Vérifs en file » et
  « À fusionner » distinguent l'attente du travail. Un outil manquant (Claude Code, Codex) est vu
  au démarrage, avec comment l'installer.
- **Décider vite.** Une croix retire une tâche d'un plan avant son lancement ; « Ajouter une
  précision » nuance la réponse à une question ; approuver une revue ouvre la suivante ; [ et ]
  parcourent les décisions de la carte « Ton tour ».
- **Retrouver.** Alt ← / Alt → (et les boutons latéraux de la souris) reviennent et repartent ; la
  palette trouve une intention par son identifiant ou son texte, et « T-3 » ouvre la revue d'une
  tâche ; les projets fermés se rouvrent (menu de l'app, Ctrl Maj T). Le zoom, « Ne pas déranger »
  et l'onglet des Réglages sont retenus. Le titre de la fenêtre dit ce qui t'attend.
- **Copier.** Identifiants, branches et sorties de vérification se copient d'un clic ; une erreur
  reste affichée jusqu'à ce que tu la fermes, avec « Copier ».

## Raccourcis

« ? » les montre tous, partout dans l'app (aussi dans Réglages › Apparence).

| Touches              | Action                                                |
| -------------------- | ----------------------------------------------------- |
| Ctrl N               | Nouvelle intention                                    |
| Entrée / Maj Entrée  | Envoyer au manager / aller à la ligne                 |
| Ctrl K               | Palette de commandes                                  |
| Ctrl J               | Ton tour : la décision suivante                       |
| G puis N/F/M/C       | Maintenant, Feuille de route, Mémoire, Coûts          |
| Ctrl ,               | Réglages                                              |
| Alt ↑ / Alt ↓        | Intention précédente, suivante                        |
| Alt ← / Alt →        | Revenir, repartir                                     |
| Ctrl Maj F           | Filtrer les intentions                                |
| [ / ]                | Décision précédente, suivante                         |
| Ctrl F               | Chercher dans le fil ou la Mémoire                    |
| F2                   | Renommer l'intention                                  |
| Ctrl O / Ctrl Maj T  | Ouvrir un projet / rouvrir le dernier fermé           |
| Ctrl Tab, Ctrl 1…9   | Projet suivant, projet n                              |
| Ctrl `               | Shells du projet                                      |
| Ctrl + / - / 0       | Zoom                                                  |
| Ctrl Q               | Quitter (les agents s'arrêtent)                       |
| Alt                  | Menu de l'app                                         |
| Échap                | Fermer menu, palette ou panneau ; quitter un champ    |
| ?                    | Tous les raccourcis                                   |

## Prochaines étapes

1. Un instantané de l'état quand le journal deviendra vraiment gros : à deux ans de travail
   intensif l'ouverture prend 0,46 s, elle en prendrait environ 2,5 à dix ans.
2. Les chapitres au-delà des 2 000 gardés, relus depuis le journal pour qui veut remonter très
   loin.
