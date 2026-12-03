<p align="center">
  <img src="docs/logo.png" width="112" alt="Atlas Editor">
</p>

<h1 align="center">Atlas Editor</h1>

<p align="center">
  <b>L'atelier où des agents IA écrivent le code, et où tu diriges.</b><br>
  Windows · macOS · natif (Rust + GPUI), sans navigateur embarqué
</p>

<p align="center">
  <a href="https://github.com/Convicts42/ADE/releases/latest"><img src="https://img.shields.io/github/v/release/Convicts42/ADE?label=version" alt="Dernière version"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue" alt="Licence MIT"></a>
</p>

---

Tu écris une **intention** (« ajoute les tests du module de sauvegarde », « mène le jalon 2 de la
feuille de route »). Un **manager** (Codex ou Claude Code) en discute avec toi, puis la découpe en
tâches. Des **sessions Claude Code** les réalisent en parallèle, chacune sur sa branche Git.
Atlas Editor vérifie leur travail (build, tests), le fait relire par un autre agent, le fusionne,
pousse et suit la CI. Toi, tu valides le plan avant et le résultat après. Le reste du temps, il ne
te dérange que pour une décision qui te revient vraiment.

L'interface est en français.

## Ce qu'il fait

- **Un fil par intention.** Ta demande, les réponses du manager, le plan, les questions (une
  réponse en un clic) et la livraison, au même endroit.
- **Des sessions en parallèle, sans conflits.** Chaque tâche a sa branche et son dossier de
  travail, gardé d'une tâche à l'autre avec ses builds : seul ce qui change est recompilé. Deux
  tâches qui toucheraient les mêmes fichiers ne tournent jamais en même temps.
- **Vérifié avant d'être fusionné.** Les commandes du projet (Cargo, npm, Go, pytest…) passent sur
  la branche de chaque tâche, puis un second agent la relit. Une tâche verte fusionne seule, et
  ta branche suit dès que ton dossier est propre.
- **Git et la CI gérés pour toi.** Quand une intention est prête, Atlas Editor pousse vers
  `origin` et suit les GitHub Actions. Le résultat (runs, jobs en échec, fin du journal) va au
  manager, qui corrige ou cite la preuve.
- **Une feuille de route en jalons**, chacun avec ses critères de sortie, menés jusqu'au bout.
- **Une mémoire du projet** : tes décisions, ce que les agents ont appris, une carte du dépôt.
  Elle est donnée d'office aux agents suivants, pour qu'un gros projet reste abordable.
- **Autonome, sans perdre la main.** Les sessions ne te demandent aucune permission : Atlas
  Editor refuse ce qui publie, arrête des programmes ou touche au système, accorde le reste, et
  garde une trace de chaque réponse.
- **Coûts et abonnements suivis.** Jetons par tâche, limites Claude et ChatGPT, pause automatique
  avant la limite.
- **Un budget par intention.** Chaque plan est estimé en part de ta semaine Claude avant que tu le
  lances. Au plafond (10 % par défaut), plus rien ne part sans toi.
- **Il tourne la nuit sans toi.** Un chien de garde arrête les agents muets et les boucles. Le
  pilote automatique mène les jalons de la feuille de route dans le budget que tu lui donnes. À ton
  retour, « Pendant ton absence » résume ce qui a été livré, ce qui s'est arrêté et ce que ça a
  coûté.
- **Sans mauvaise surprise.** Rien de destructif sans confirmation, des brouillons qui ne se
  perdent pas, chaque attente expliquée, une tâche qui s'arrête et se relance d'un clic. « ? »
  montre tous les raccourcis.
- **Sobre.** Une app native de quelques dizaines de Mo : la mémoire va aux agents, pas à l'interface.

## Installer

Atlas Editor pilote des outils que tu installes à part, une fois :

- [Git](https://git-scm.com) ;
- [Claude Code](https://docs.anthropic.com/claude-code) pour les sessions (`npm install -g @anthropic-ai/claude-code`, puis `claude` pour te connecter) ;
- [Codex CLI](https://github.com/openai/codex) pour le manager et la relecture, par défaut (`npm install -g @openai/codex`, puis `codex login`).
  Claude Code peut tenir ces rôles à la place (Réglages › Agents) ;
- facultatif : le [GitHub CLI](https://cli.github.com) (`gh auth login`), pour suivre la CI de tes projets.

### Windows

1. Télécharge `AtlasEditor-<version>-windows-x64.zip` depuis la
   [dernière release](https://github.com/Convicts42/ADE/releases/latest) et décompresse-le.
2. Dans ce dossier : `powershell -ExecutionPolicy Bypass -File installer.ps1`
   (`-Desktop` ajoute un raccourci sur le Bureau).
3. Lance **Atlas Editor** depuis le menu Démarrer.

Il s'installe pour toi seul, sans droits d'administrateur, dans `%LOCALAPPDATA%\Programs\Atlas Editor`.

### macOS (Apple Silicon et Intel)

1. Télécharge `AtlasEditor-<version>-macos-universal.zip` depuis la
   [dernière release](https://github.com/Convicts42/ADE/releases/latest) et ouvre-le.
2. Glisse **Atlas Editor.app** dans **Applications**.
3. L'app n'est pas notarisée par Apple. La première fois, retire la quarantaine dans le Terminal :
   ```bash
   xattr -dr com.apple.quarantine "/Applications/Atlas Editor.app"
   ```
4. Lance-la depuis le Launchpad ou Spotlight. Au premier lancement, elle te demande le dossier
   d'un projet.

### Premier pas

Ouvre le dossier d'un projet sous Git (« + » ou Ctrl O, ⌘O sur Mac), puis écris ta première
intention (Ctrl N, ⌘N). Atlas Editor range son journal dans `<projet>/.zyvro/`, exclu de Git, et
rouvre tes projets au lancement suivant. Fermer la fenêtre ne l'arrête pas : les agents
continuent, et une notification te prévient quand une décision t'attend.

## Mises à jour

Atlas Editor regarde les releases de ce dépôt toutes les 6 heures, avec `gh` s'il est connecté,
sinon avec l'API publique de GitHub. Une nouvelle version est téléchargée en arrière-plan. Elle
s'installe quand tu quittes l'app, ou tout de suite avec « Redémarrer » dans la barre d'état.
Réglages › Projet › Mises à jour donne l'état et « Vérifier maintenant ».

## Compiler depuis les sources

Il faut Rust stable (1.89 ou plus) et, sous Windows, les outils de build de Visual Studio. Sur
Mac, il faut les outils en ligne de commande d'Apple (`xcode-select --install`).

```bash
cargo run -p zyvro -- <dossier d'un projet>   # l'app, en debug
cargo test --workspace
```

Pour construire les paquets :

- Windows : `powershell -ExecutionPolicy Bypass -File tools\dist.ps1` produit `dist\AtlasEditor-<version>-windows-x64.zip` ;
- macOS : `./tools/dist-macos.sh` produit `dist/Atlas Editor.app`. Ajoute `--install` pour la
  copier dans /Applications, `--universal` pour réunir Apple Silicon et Intel.

**Publier une version** : `powershell -ExecutionPolicy Bypass -File tools\release.ps1 0.4.0`. Le
script change la version, la commite, pose le tag et pousse. GitHub Actions construit alors
Windows et macOS, puis publie la release, et les apps installées s'y mettent à jour seules.

L'organisation du code tient en trois crates : `zyvro-core` (domaine, journal d'événements,
outils typés, sans entrée-sortie), `zyvro-engine` (journal sur disque, serveur MCP local,
orchestrateur des agents, Git, CI) et `zyvro-app` (l'interface GPUI). « Zyvro » est le nom
d'origine du projet : il reste dans ces noms internes. Tout le fonctionnement est décrit dans
le **[guide détaillé](docs/GUIDE.md)**.

## Licence

[MIT](LICENSE).
