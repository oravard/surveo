# Surveo — réalisation

Ce document dit comment Surveo est réalisé : architecture, fichiers,
tests, mesures, limites. Un travail proposé ou en cours y garde son
ordre de réalisation ; une fois fait, il est décrit au présent. Le
comportement attendu est défini dans SPEC.md, auquel ce document renvoie
par les identifiants de règles.

## Ordre de réalisation

| Phase | Contenu | État |
|---|---|---|
| 0. Spécification | SPEC.md | Fait |
| 1. Maquette | `maquette/console-surveo.html`, validée (SPEC.md, 9.10) | Fait |
| 2. Prototypes techniques | Lever les risques techniques un par un (ci-dessous) | Fait |
| 3. Architecture | Composants, protocole, organisation du code, à partir des résultats de la phase 2 | Validée ([Architecture](#architecture)) ; questions ouvertes reportées au développement |
| 4. Développement | Par incréments complets, en commençant par une séance minimale | En cours : tranches 1 à 11 faites ([1.2](#12-séance-minimale), [2.2](#22-maîtrise-en-séance), [3.1](#31-pédagogie-en-séance), [4.1](#41-communication-en-séance), [7.5](#75-mises-à-jour), [6.4](#64-appairer-une-console), [7.6](#76-reconfiguration-dune-salle), [4.2](#42-voir-un-écran-en-grand), [6.5](#65-plusieurs-consoles-sur-une-séance), [7.7](#77-mise-à-jour-des-consoles), [5.2](#52-repérage-des-jeux)) |

### Phase 2 — prototypes techniques

Chaque prototype isole un risque et répond à une question précise, avec
un critère de réussite fixé à l'avance. Son code est jetable et vit dans
`prototypes/<nom>/`. Ses résultats (mesures, limites, décision) sont
consignés dans le chapitre de ce document qui correspond au thème de
SPEC.md concerné. Un prototype qui échoue remet en cause un choix
(Rust et Tauri, architecture du relais) avant qu'on ne bâtisse dessus.

| Ordre | Prototype | Question | Critère de réussite | SPEC.md | État |
|---|---|---|---|---|---|
| 1 | `relais` | Un relais en Rust tient-il une salle de 30 agents connectés en sortie, avec des miniatures et des commandes, en chiffrant et en authentifiant par la clé d'établissement ? | 30 agents simulés sur un portable ; une commande arrive en moins de 200 ms ; miniatures à 1 image/s soutenues ; découverte du relais par annonce sur le réseau local | Chap. 6, 7 | Fait ([7.1](#71-prototype-relais)) |
| 2 | `capture` | Peut-on capturer l'écran sans droits d'administration sous Windows, X11 et Wayland (GNOME, KDE, COSMIC), et à quel prix ? | Miniature à 1 image/s pour moins de 5 % d'un cœur ; sous Wayland, consentement demandé une seule fois puis mémorisé | Chap. 1 (AFF), 4 (DIFF) | Fait ([1.1](#11-prototype-capture)) : Windows, X11, Wayland COSMIC, GNOME et KDE |
| 3 | `sans-admin` | Peut-on installer l'agent, le démarrer à l'ouverture de session, appliquer un proxy utilisateur et rétablir exactement le réglage d'origine, sans droits d'administration ? | Aucune élévation demandée ; réglage d'origine rétabli à l'identique ; liste des navigateurs qui respectent le proxy | Chap. 1 (RESTR-4), 2 (WEB, MODE), 7 (INST) | Fait ([2.1](#21-prototype-sans-admin)) |
| 4 | `tauri` | La console Tauri peut-elle embarquer le relais et afficher le plan alimenté par le prototype 1 ? Le panneau élève peut-il s'afficher dans une vue web côté agent ? | Console fonctionnelle sous Windows et Linux ; WebView2 disponible sans droits d'administration sur les postes Windows visés | Chap. 7 (RELAIS-1), 9 | Fait ([7.2](#72-prototype-tauri)) : pare-feu à confirmer avec un compte standard |
| 5 | `classifieur` | Le classifieur CamemBERT, converti en ONNX et quantifié, tourne-t-il sur un poste élève modeste depuis Rust ? | Moins de 150 Mo sur disque, moins de 300 Mo de mémoire, moins de 100 ms par phrase ; sinon, plan B avec un modèle distillé | Chap. 5 (IA-2, SENS-3) | Fait ([5.1](#51-prototype-classifieur)) |
| 6 | `antivirus` | Comment Microsoft Defender et les antivirus courants des établissements réagissent-ils à l'agent, signé ou non ? | Aucun blocage d'un binaire signé ; sinon, liste des comportements en cause et des ajustements | Chap. 5, 7 | Conclu pour l'essentiel ([7.3](#73-prototype-antivirus)) : Defender ne bloque aucun comportement ; décision en SPEC INST-7 ; vrai certificat à vérifier au jalon crédibilité |

Le prototype 1 vient en premier : il ne dépend d'aucune bibliothèque
système et sert de base aux prototypes 2 et 4. Les prototypes 3 et 6
gagnent à être menés sur de vrais postes de salle (par exemple un poste
géré par la Région), où l'on n'a justement pas les droits
d'administration.

### Environnement de test

- **Linux, Wayland** : poste de développement sous Fedora 44, session
  Wayland avec le bureau COSMIC. GNOME, KDE et une session X11 sont
  testés en machines virtuelles (VirtualBox et libvirt sont disponibles).
- **Windows** : machine virtuelle Windows 10 ou 11, et si possible un
  poste réel de salle sans droits d'administration.
- **Outils** : Rust 1.98 et Node 22 sont installés. Bibliothèques de
  développement à ajouter pour les prototypes 2 et 4 :
  `pipewire-devel`, `clang` (liaisons PipeWire), `webkit2gtk4.1-devel`,
  `gtk3-devel`, `openssl-devel`, `librsvg2-devel`,
  `libappindicator-gtk3-devel`, puis `cargo install tauri-cli`.

## Architecture

Ce chapitre fixe l'architecture globale à partir des résultats de la
phase 2 : les composants, le protocole qui les relie, où vit l'état, et
l'organisation du code. C'est une **proposition datée (30 octobre 2026),
à valider**, qui sert de base à la phase 4 (développement). Les règles de
comportement sont dans SPEC.md, auquel ce chapitre renvoie par leurs
identifiants ; les choix techniques validés le sont par les prototypes de
la phase 2 (chapitres 1 à 7 de ce document).

### Vue d'ensemble

Trois programmes et des bibliothèques partagées, tous en Rust ; toutes
les interfaces en TypeScript (VISION.md §8).

```
   poste élève            poste élève              poste enseignant
  ┌───────────┐          ┌───────────┐            ┌──────────────────┐
  │  agent    │          │  agent    │            │  console (Tauri) │
  │ + panneau │   …      │ + panneau │            │  + relais (opt.) │
  └─────┬─────┘          └─────┬─────┘            └─────────┬────────┘
        │ sortie TLS           │ sortie TLS                 │ sortie TLS
        └──────────────┬───────┴────────────────────────────┘
                       ▼
                 ┌───────────┐   un relais par établissement, à l'un de
                 │  relais   │   trois emplacements : dans la console,
                 └───────────┘   sur un serveur du lycée, ou hébergé (FR)
```

- **Agent** (poste élève) : programme Rust, sans fenêtre, plus un
  **panneau élève** en vue web (AGENT-3, prototype `tauri`). Se connecte
  **en sortie** au relais (RELAIS-4), n'écoute jamais le réseau (7.2,
  enseignement 4). Il capture l'écran (prototype `capture`), applique les
  restrictions (prototype `sans-admin`), exécute les classifieurs locaux
  (prototype `classifieur`), et affiche à l'élève le TP, les messages, les
  sondages et la demande d'aide.
- **Console** (enseignant) : application **Tauri 2** (cœur Rust, interface
  TypeScript, prototype `tauri`). Elle peut **embarquer le relais**
  (RELAIS-1, relais dans la classe) via `relay_core`. Elle porte le plan
  de salle, les miniatures, et conduit la séance.
- **Relais** : le **même** programme Rust aux trois emplacements
  (RELAIS-1, RELAIS-2). Il route entre membres d'un même établissement
  (CONF-4), n'accepte que des connexions en sortie, authentifie par la
  clé d'établissement (6.1), garde seulement la dernière miniature de
  chaque poste et borne ses files (7.1, « à reprendre »).
- **Bibliothèques partagées** : voir « Organisation du code ».

### Protocole

- **Transport** : WebSocket sur TLS (`tokio` + `tokio-tungstenite` +
  `rustls`/*ring*), éprouvé par le prototype `relais` (7.1). Le certificat
  TLS du relais peut rester auto-signé : la confiance vient de la clé
  d'établissement, pas d'une autorité (6.1).
- **Authentification** : échange mutuel par certificats de membre signés
  par la clé d'établissement Ed25519, lié à une valeur exportée de la
  session TLS (6.1). Un membre d'un autre établissement est refusé et
  journalisé (CONF-3). Un poste d'une version plus ancienne du protocole
  est accepté pour sa seule mise à jour (MAJ-6), de même qu'une console
  jointe à partir du protocole 10 (MAJ-10) : l'authentification et les
  messages de la mise à jour gardent leur forme d'une version à l'autre
  (7.5, 7.7).
- **Deux types de trames** :
  - **messages de contrôle** typés, sérialisés par `serde` (JSON au
    prototype ; choix du format compact à trancher, voir questions
    ouvertes), avec un **champ de version** du protocole ;
  - **trames binaires** pour le volumineux (miniatures, diffusion
    d'écran, transfert de fichiers), préfixées par l'identifiant du poste
    (7.1). Pour les miniatures, le relais ne conserve que la plus récente
    par poste.
- **Adressage** : une commande vise la séance entière, une sélection de
  postes, ou un seul poste (prototype `tauri`). Les retours (aide, rendus,
  réponses aux sondages, « traité ») remontent des agents vers les
  consoles.
- **Acquittements** : les commandes de restriction sont acquittées poste
  par poste (RETOUR-1, mesuré au prototype `relais`). Les miniatures sont
  au mieux (dernière connue). Les rendus sont fiables, avec reprise
  (RENDU-3).
- **Report pendant une déconnexion** : un message, un TP ou un fichier
  destiné à un poste momentanément absent lui parvient à son retour, tant
  que la séance est ouverte (MSG-5, TP-2, DISTRIB-4). C'est la console
  qui garde ces éléments et les renvoie à la reconnexion, le relais rien
  (2.2, 3.1, 4.1).
- **Familles de messages** (dérivées de SPEC) : présence et état des
  postes (SALLE-1, MODE-2) ; miniatures (chap. 1, AFF) ; restrictions
  (chap. 2 : pause, filtrage, fermeture d'application, mode examen) ;
  pédagogie (chap. 3 : TP, étapes, rendus, distribution, sondages) ;
  communication (chap. 4 : messages, conversation, aide, diffusion) ;
  configuration poussée signée (chap. 7, RECONF-1) ; appairage (6.5) ;
  mises à jour signées (7.6) ; entrées du journal d'audit (6.7).
- **Chiffrement de bout en bout** : objectif, non tenu en v1 (6.10,
  HEBERG-3). En v1, le relais voit ce qu'il route ; la confidentialité
  repose sur TLS de bout à bout de chaque lien et sur la confiance
  d'établissement.

### État et stockage

Principe directeur, issu du chapitre 8 : **le relais voit et garde le
moins possible** ; l'état durable est du côté console/établissement ;
l'agent est **autonome** pendant une coupure.

- **Agent** (poste) : garde localement de quoi tenir une déconnexion —
  son identité (certificat de membre + clés), son rattachement, le dernier
  relais et la dernière configuration reçus, le **journal de remise en
  état** (valeurs d'origine à restaurer, prototype `sans-admin`), le jeton
  de restauration de la capture, et l'état de son TP en cours (étapes
  terminées, rendus envoyés, rendus en attente d'envoi). Cela satisfait
  RESTR-2, RESTR-3, TP-3 et RENDU-3 sans que le relais ait à mémoriser
  l'état du poste. Rangé dans le dossier utilisateur
  (`~/.local/share/surveo/agent`, `%LOCALAPPDATA%\Surveo\Agent`), avec
  l'exécutable installé sans droits d'administration ; la console range
  ses fichiers à côté (`…/console`, `…\Console`).
- **Console responsable** (celle qui a ouvert la séance, MULTI-2) : tient
  l'état **autoritatif de la séance** — postes joints, noms de la séance,
  restrictions et TP appliqués, ordre de la file d'aide (AIDE-2), rendus
  reçus. Un poste qui se reconnecte se resynchronise depuis elle, via le
  relais. Les consoles jointes à la séance en reçoivent une copie à chaque
  changement, et lui demandent ce qu'elles veulent y faire (6.5).
- **Relais** : route et ne bufferise qu'au minimum (dernière miniature par
  poste ; au besoin une courte file bornée de messages de séance pour un
  poste brièvement absent). Il ne persiste pas le contenu.
- **Données durables** (chap. 8, DATA-1) : rendus de TP rangés côté
  enseignant par séance → TP → poste (RENDU-6) ; configuration (salles,
  plans, listes, rattachements), journal d'audit et traçabilité
  éventuelle côté établissement/relais. Suppression automatique à
  l'échéance (CONSERV-3).

### Dimensionnement

Chiffres tirés des prototypes `relais` (7.1) et `capture` (1.1). Tout le
trafic vient des **miniatures** ; présence, commandes et acquittements
sont négligeables. Rappel : l'image d'écran est **désactivée par défaut**
(AFF-4), elle ne circule que quand l'enseignant affiche les écrans.

Miniatures réelles mesurées : 1,5 à 8 Ko (≈ 8 Ko au pire, GNOME). Pour
une classe de 30 postes à 1 image/s, écrans affichés :

| Flux | Débit |
|---|---|
| Montée d'un agent vers le relais | ~8 Ko/s ≈ 64 kbit/s |
| 30 agents → relais | ~240 Ko/s ≈ 1,9 Mbit/s |
| Relais → une console | ~240 Ko/s ≈ 1,9 Mbit/s |
| Total vu par le relais (1 classe, 1 console) | ~0,5 Mo/s ≈ 3,8 Mbit/s |
| Plan de salle sans écrans (défaut) | quasi nul |

Chaque console supplémentaire sur la séance (MULTI-1) ajoute autant en
sortie du relais.

**Le relais est léger en CPU et en mémoire** : le prototype a tenu 300
agents (≈ 10 classes) à 1 image/s avec des miniatures factices de 14 à
26 Ko, pour 6,2 Mo/s, **2 % d'un seul cœur** et **57 Mo** de RAM, sans
acquittement manquant. Avec les miniatures réelles (~8 Ko), ~2,4 Mo/s
pour 300 agents. Le facteur d'échelle d'un **relais hébergé** n'est donc
pas le CPU mais la **bande passante** : ~10 classes écrans affichés
≈ ~40 Mbit/s agrégés, qu'un serveur absorbe aisément et qu'on peut
répartir par établissement (RELAIS-3, VISION.md §6).

**Diffusion d'écran** (DIFF-1, mesurée en 4.1) : une image part une
fois de la console vers le relais, qui la remet à chaque poste. Pour 30
postes, 4 images/s de 200 Ko : 187 Mbit/s en sortie du relais, toutes
les images remises, 3 % d'un cœur. Le relais suit donc sans peine ; le
**réseau de la salle** fixe la limite (un lien à 100 Mbit/s ne suffit
pas pour un écran qui change sans cesse, les postes sautent alors des
images). Un écran immobile ne repart que toutes les deux secondes.

**À mesurer avant de conclure** : la taille réelle des images de
diffusion d'un bureau ordinaire, et le **mode focus** (AFF-3, image plus
grande et plus rapide à la demande). Les chiffres ci-dessus ont été pris
sur une seule machine, sans latence ni pertes de réseau réelles (7.1).

### Identité et confiance

- **Identité en couches** (chap. 1, VISION.md §8) : poste (socle,
  toujours présent) → place dans la salle (plan) → séance → élève
  (facultatif, par séance).
- **Clé d'établissement** Ed25519 créée localement (CONF-1) ; chaque
  relais, console et agent a sa paire de clés et un **certificat de
  membre** {établissement, membre, rôle, clé publique} signé par
  l'établissement (6.1).
- **Appairage** d'une console par code court et temporaire, via le relais,
  hors ligne (PAIR-1 à PAIR-4). **Retrait** d'une console (PAIR-5) :
  l'établissement publie une liste de révocation signée, poussée dans la
  configuration ; un poste n'obéit plus à une console révoquée (CONF-3).
- **Rôles** (enseignant, technicien, établissement) portés par le
  certificat de membre ; la console n'expose que ses rôles (ROLE-3), le
  poste ne vérifie l'autorisation qu'à l'action (CONF-3) : le relais joint
  à chaque commande les rôles de la console émettrice (6.2).
- **Configuration et mises à jour signées** (RECONF-1, MAJ-2) : un relais,
  même compromis, ne peut pas pousser de code ni de configuration non
  signés. Les mises à jour sont signées par la **clé du projet**, que
  seul le projet détient, et non par la clé d'établissement (7.5).

### Capacités par plateforme

Un module d'abstraction par système, derrière des traits Rust, avec une
implémentation par OS (éprouvées par les prototypes `capture` et
`sans-admin`) :

- **Capture** : Wayland (portail ScreenCast + PipeWire, jeton de
  restauration ; cadence à la demande sous GNOME/KDE, flux suspendu sous
  COSMIC — 1.1), X11 (`GetImage`), Windows (`xcap`, puis API de
  duplication du bureau à étudier). Un seul écran en v1. Deux réglages :
  miniatures (320 pixels, une par seconde) et diffusion (1600 pixels,
  4 images/s, zone choisie, image inchangée retenue — 4.1).
- **Restrictions** : filtrage par proxy de l'utilisateur (WinINet sous
  Windows, `gsettings` sous Linux ; mode PAC sans droits d'administration,
  2.1), démarrage de session (clé `Run` / `~/.config/autostart`), écran en
  pause (fenêtre de recouvrement), fermeture d'application. Chaque action
  relève la valeur d'origine et la restaure (RESTR-4).
- **Modes de déploiement** (MODE-1 à MODE-6) : la même base, mais sans
  droits d'administration le filtrage cesse avec l'agent (PAC) et ne porte
  que sur les navigateurs ; la console affiche le mode de chaque poste.

### IA sur le poste

Éprouvé par le prototype `classifieur` (5.1) :

- **Classifieurs locaux** exécutés sur le poste par ONNX Runtime depuis
  Rust (IA-2, SENS-3) ; le modèle n'est pas livré avec l'agent : livré
  avec la console et signé par la clé du projet, il est tiré par le
  relais à l'activation du module, et chargé seulement pendant les
  séances où l'analyse a lieu (SENS-2, SENS-11 ; 5.3). Rien n'est
  exfiltré.
- Le **texte saisi** est lu par l'accessibilité du système (UI
  Automation, AT-SPI), dans le champ qui a le focus, sans hook clavier
  (SENS-8 ; 5.3).
- Le **repérage des jeux** (5.2) n'a pas besoin de modèle : une liste de
  référence livrée dans l'agent, en Rust pur, sans ONNX Runtime.
- **IA générative** : les requêtes passent par le relais de l'enseignant,
  qui choisit la destination (local, Mistral, Google… — SPEC 5.6).

### Organisation du code

Un espace de travail Cargo à la racine du dépôt ; les prototypes
(`prototypes/`) en sont exclus. Les applications réutilisent des crates
communes :

| Crate | Dossier | Rôle |
|---|---|---|
| `surveo-protocol` | `crates/` | Messages de contrôle et trames binaires, version du protocole. Partagée par tous. |
| `surveo-identity` | `crates/` | Clé d'établissement, certificats de membre et rôles, paquet de rattachement (6.1, 6.2) ; appairage par code et liste signée des consoles retirées (6.4) ; versions et module de vigilance signés par la clé du projet, et l'outil `surveo-signer` qui les signe (7.5, 5.3) ; configuration de l'établissement signée (7.6). |
| `surveo-net` | `crates/` | WebSocket sur TLS, authentification mutuelle liée à la session TLS, recherche du relais sur le réseau local. |
| `surveo-relay-core` | `crates/` | Moteur du relais, autonome ou embarqué dans la console (7.4). |
| `surveo-platform` | `crates/` | Capacités par OS : capture d'écran, démarrage de session, proxy de l'utilisateur, applications de la session et fenêtre au premier plan, texte du champ où l'utilisateur écrit (accessibilité), fichiers de l'utilisateur (Documents, ouverture), dossiers. |
| `surveo-update` | `crates/` | Mise à jour d'un programme par le relais, commune à l'agent et à la console jointe : version proposée vérifiée, tirée et gardée prête ; remplacement de l'exécutable et relance ; verrou d'instance (7.5, 7.7). |
| `surveo-agent` | `apps/agent/` | Agent du poste élève : un cœur sans interface (`lib`) et l'application Tauri (`main`). |
| `surveo-console` | `apps/console/` | Console : un cœur sans interface (`lib`, dont la liaison d'une console jointe au relais d'une autre, la configuration de l'établissement et plusieurs consoles sur une séance), l'application Tauri qui embarque le relais ou se joint à celui de l'établissement (`main`). |

Le binaire relais autonome (relais d'établissement ou hébergé) viendra
avec l'étape 16 ; le moteur est déjà le même.

- **Interfaces** : Svelte 5 et TypeScript, construites par Vite, dans
  `ui/` : un seul projet npm, deux interfaces (`ui/console`,
  `ui/agent`) et une partie commune (`ui/shared` : charte, icônes de la
  maquette, polices livrées avec l'application). `npm run build` produit
  `ui/dist/console` et `ui/dist/agent`, que lisent les `tauri.conf.json` ;
  il faut donc construire les interfaces avant de compiler les
  applications.
- **Types partagés Rust ↔ TypeScript** : engendrés par `ts-rs` dans
  `ui/shared/bindings/` (`cargo test export_bindings`, pour la console et
  le panneau élève), et versionnés.
- **Construction** : `scripts/build.sh` construit les interfaces, puis
  l'agent et la console pour Linux et pour Windows (compilés depuis
  Fedora, cible `x86_64-pc-windows-gnu`), et assemble dans `dist/` une
  archive par système, avec la notice d'essai (`scripts/LISEZMOI.txt`),
  les agents et les consoles des deux systèmes signés par la clé du
  projet (`mises-a-jour/`, 7.5, 7.7), le module de vigilance signé
  (`module-vigilance/`, 5.3) et les empreintes SHA-256.

### Ordre de réalisation (phase 4)

**Principe** : chaque incrément livre une **version opérationnelle et
autonome** — agent + console + relais — ne contenant que les
fonctionnalités déjà développées, mais installable et testable telle
quelle, y compris sur un **réseau local sans aucun serveur** grâce au
relais embarqué dans la console (RELAIS-1). C'est ainsi qu'on valide
chaque étape dans de vrais environnements (les salles en réseau local de
l'utilisateur, où il est administrateur). Chaque incrément est vertical
(du poste à la console) et s'achève par un build des trois composants.
Les premiers builds peuvent être non signés en Authenticode — testables
parce que l'utilisateur est administrateur de ses postes ; la signature
Authenticode est formalisée à l'étape 16 (INST-7). À partir de l'étape 5,
les agents se mettent à jour par la console (7.5).

1. **Séance minimale (et socle)** — fait ([1.2](#12-séance-minimale)) :
   mettre en place le workspace et les
   crates communes (`surveo-protocol`, `surveo-identity`, `relay_core`
   promu hors des prototypes `relais`/`tauri`), puis livrer la première
   tranche utilisable : l'agent se connecte et se place, la console (avec
   relais embarqué) montre le plan et les miniatures, on ouvre, prolonge
   et clôture une séance, et le poste revient à son état d'origine
   (chap. 1). **Premier trio autonome testable en salle.**
2. **Maîtrise** — fait ([2.2](#22-maîtrise-en-séance)) : écran en
   pause, filtrage web, fermeture d'application, mode examen, via
   `surveo-platform` (chap. 2).
3. **Pédagogie** — fait ([3.1](#31-pédagogie-en-séance)) : modèles de
   TP, lancement et suivi, rendus, distribution, sondages (chap. 3).
4. **Communication** — fait ([4.1](#41-communication-en-séance)) :
   messages, conversation, demande d'aide, diffusion d'écran (chap. 4).
5. **Mises à jour et confiance** — fait ([7.5](#75-mises-à-jour),
   [6.2](#62-les-trois-rôles), [6.3](#63-journal-daudit)) : mises à jour
   signées par la clé du projet, livrées avec la console et proposées
   hors séance ; poste plus ancien accepté pour sa mise à jour ; rôles
   dans les certificats, vérifiés par le poste ; journal d'audit et
   espace Administrer (chap. 6, 7).
6. **Appairage** — fait ([6.4](#64-appairer-une-console)) : appairage
   d'une console par code, retrait d'une console, console jointe au
   relais d'une autre (chap. 6, 7).
7. **Configuration partagée** — fait ([7.6](#76-reconfiguration-dune-salle)) :
   salles, plans et listes communes tenus par la console qui porte le
   relais, signés par la clé d'établissement et partagés par toutes les
   consoles (chap. 7).
8. **Voir un écran en grand** — fait ([4.2](#42-voir-un-écran-en-grand)) :
   l'écran d'un poste en grand sur la console, à la netteté de la
   diffusion, avant de le montrer à la classe (chap. 4).
9. **Plusieurs consoles sur une séance** — fait
   ([6.5](#65-plusieurs-consoles-sur-une-séance)) : responsable de
   séance, les autres consoles observent et agissent selon leurs rôles
   (chap. 6).
10. **Mise à jour des consoles** — fait
    ([7.7](#77-mise-à-jour-des-consoles)) : une console jointe reçoit la
    version de celle qui porte le relais (chap. 7).
11. **Repérage des jeux** — fait ([5.2](#52-repérage-des-jeux)) : premier
    classifieur d'activité, sur le poste ; une pastille sur la tuile ;
    désactivable par l'établissement et pour la séance (chap. 5).
12. **Module de harcèlement et de détresse** — fait
    ([5.3](#53-détection-de-harcèlement-et-de-détresse)) : module signé
    livré avec la console et tiré par les postes à l'activation, texte
    lu par l'accessibilité, ONNX Runtime, alertes discrètes aux consoles
    désignées ; modèle de l'ancienne version, en essai (chap. 5).
13. **Modèle de harcèlement et de détresse réentraîné** : des phrases
    scolaires neutres et un jeu d'essai indépendant, pour que le modèle
    ne signale plus des phrases ordinaires ; livré comme une nouvelle
    version du module (chap. 5).
14. **IA générative via le relais** : fournisseur choisi côté console,
    TP et sondages proposés, aide de l'IA à l'élève (chap. 5).
15. **Données et RGPD** : conservation, traçabilité en option, kit RGPD
    (chap. 8).
16. **Durcissement et diffusion** : signature du code et soumission aux
    éditeurs d'antivirus (INST-7, 7.3), paquets d'installation, relais
    d'établissement et hébergé, configuration de poste poussée aux
    agents et changement de relais (RECONF-1 à RECONF-3), deux modes de
    déploiement.

À chaque incrément à partir du premier, le résultat est un jeu
agent/console/relais déployable sur une salle pour l'éprouver.

### Décisions

30 octobre 2026 : architecture proposée et validée ; les questions
ouvertes ci-dessous sont reportées au développement (leur impact
s'éclaircira en avançant).

- Trois programmes Rust (agent, console Tauri, relais), interfaces en
  TypeScript ; le relais est le même binaire aux trois emplacements.
- Transport WebSocket/TLS, authentification par la clé d'établissement
  (6.1), confirmés par les prototypes `relais` et `tauri`.
- Contrôle en messages typés `serde` versionnés ; volumineux en trames
  binaires préfixées par le poste.
- **Relais mince** : l'état durable est côté console/établissement,
  l'agent est autonome pendant une coupure ; le relais route et garde le
  minimum. Cohérent avec l'objectif de chiffrement de bout en bout (6.10).
- Capacités système derrière un trait par OS (`surveo-platform`).
- Types Rust ↔ TypeScript engendrés depuis Rust.
- Développement phase 4 par tranches verticales, à partir d'une séance
  minimale.
- Chaque incrément de la phase 4 est une **version opérationnelle
  autonome** (agent + console + relais embarqué), testable en salle sur
  réseau local sans serveur, ne contenant que les fonctionnalités déjà
  faites (demande de l'utilisateur, 30 octobre 2026).
- 31 octobre 2026, au début de la tranche 1 : interfaces en **Svelte 5**
  et TypeScript, construites par Vite (choix de l'utilisateur) ; types
  engendrés par **ts-rs** ; messages de contrôle en **JSON** tant que le
  débit ne le remet pas en cause (les miniatures, seul flux important,
  sont en binaire).
- 31 octobre 2026, à la tranche 3 : transferts de fichiers tirés par le
  destinataire, morceau par morceau ; tailles maximales, retrait des
  fichiers distribués modifiés, ouverture du panneau élève et sondage
  unique confirmés par l'utilisateur (SPEC.md, 3.9).
- 31 octobre 2026, à la tranche 4 : images de diffusion envoyées par la
  console au relais une seule fois avec la liste des postes visés, et
  réémission par la console de l'écran d'un poste diffusé ; limites de
  la conversation, zone tracée sur l'aperçu, qualité de la diffusion et
  fenêtre fermable chez l'élève confirmées par l'utilisateur (SPEC.md,
  4.9).
- 2 novembre 2026, au début de l'étape 5 : l'étape « Rôles et
  confiance » est coupée en deux tranches (choix de l'utilisateur) :
  d'abord les mises à jour, les rôles et le journal d'audit, utiles tout
  de suite à une salle à une seule console ; ensuite les consoles
  multiples, qui demandent une console jointe au relais d'une autre et
  une configuration partagée. Les étapes suivantes sont renumérotées.
- 2 novembre 2026, à la tranche 5 : les mises à jour sont signées par
  une clé du projet, distincte des clés d'établissement, créée une fois
  et gardée hors du dépôt (`~/.config/surveo/cle-projet.json`) ; la
  console livre l'agent de sa version pour chaque système ; ce qu'échange
  un poste plus ancien pour sa mise à jour garde sa forme d'une version à
  l'autre (7.5).
- 3 novembre 2026, au début de l'étape 6, choix de l'utilisateur :
  l'étape « Plusieurs consoles » est coupée en deux. D'abord
  l'appairage, le retrait et la console jointe ; ensuite la
  configuration partagée, la séance à plusieurs consoles et la mise à
  jour des consoles. Les étapes suivantes sont renumérotées. Le rôle
  établissement accordé par un code remet la clé d'établissement ; une
  seule console porte le relais ; les plans seront partagés et signés à
  l'étape 7 (SPEC.md, 6.9). Appairage par SPAKE2 et ChaCha20-Poly1305
  (crates `spake2`, `chacha20poly1305`) : un code court ne se devine pas
  en écoutant le réseau (6.4).
- 3 novembre 2026, au début de l'étape 7, découpage laissé au choix de
  la réalisation par l'utilisateur : « Plusieurs consoles » devient
  trois étapes, la configuration partagée (7), plusieurs consoles sur
  une séance (8) et la mise à jour des consoles (9) ; les suivantes sont
  renumérotées. La configuration de poste poussée aux agents (changement
  de relais, RECONF-1 à RECONF-3) rejoint le relais d'établissement
  (étape 12) : tant que le relais est dans une console, il n'y a pas
  d'autre relais où basculer. La configuration est tenue par la seule
  console qui porte le relais, qui la signe avec la clé d'établissement
  (SPEC.md, 7.9 ; 7.6).
- 5 novembre 2026, après l'étape 7, ajout demandé par l'utilisateur :
  voir l'écran d'un poste en grand avant de le montrer à la classe
  devient l'étape 8 ; les suivantes sont renumérotées (plusieurs
  consoles sur une séance : 9 ; durcissement et diffusion : 13). La vue
  en grand est une diffusion vers la seule console, qui devient la
  diffusion vers la classe sans relancer la capture (SPEC.md, 4.9 ;
  4.2).
- 7 novembre 2026, à l'étape 9, choix de l'utilisateur : une console
  enseignant jointe observe et communique, sans restrictions ni
  pédagogie ni diffusion ; on se joint par un geste explicite ; l'élève
  voit le nom des consoles jointes ; la console responsable fermée, les
  autres attendent son retour (SPEC.md, 6.9). Réalisation : la console
  responsable reste seule à commander les postes ; les autres lui
  demandent leurs actions par le relais, comme pour la configuration
  (7.6), et reçoivent d'elle l'état de la séance. Seule la vue en grand
  part directement vers le poste, qui tient un bail par console (6.5).
- 29 novembre 2026, à l'étape 10, choix de l'utilisateur : une console
  qui ne peut plus travailler avec le relais installe sa mise à jour dès
  qu'elle est prête, hors séance ; une console d'une version proche
  propose de redémarrer, sinon l'installe à son lancement suivant ; les
  consoles ne sont jamais figées ; une console jointe plus récente est
  refusée avec le remède (SPEC.md, 7.9). Réalisation : la console qui
  porte le relais livre sa propre version, signée par la clé du projet,
  par des messages entre consoles à forme figée ; la console jointe la
  vérifie et l'installe avec le code de mise à jour de l'agent, sorti
  dans le crate `surveo-update` (7.7).
- 29 novembre 2026, au début de l'étape 11, choix de l'utilisateur :
  l'étape « IA » est coupée en trois, le repérage des jeux (11), le
  module de harcèlement et de détresse (12) et l'IA générative (13) ;
  les suivantes sont renumérotées (données et RGPD : 14 ; durcissement et
  diffusion : 15). Le repérage compare la fenêtre au premier plan, les
  applications ouvertes et les sites vus par le filtrage à une liste de
  référence livrée dans l'agent, sans modèle appris : l'ancien modèle de
  titres ne reconnaissait que les jeux de son corpus synthétique
  (SPEC.md, 5.9 ; 5.2).
- 29 novembre 2026, à l'étape 12, choix de l'utilisateur : le texte est
  lu par l'accessibilité du système, dans le champ qui a le focus ; le
  module (modèle, ONNX Runtime des deux systèmes, runtime Visual C++)
  est livré dans l'archive de la console et signé par la clé du projet ;
  deux niveaux d'alerte, discrètes ; alertes à la console responsable et
  aux consoles désignées. Mesuré en cours d'étape : le modèle de
  l'ancienne version alerte sur des phrases ordinaires de classe ;
  l'étape livre la mécanique avec ce modèle, en essai, et une étape 13
  le réentraîne ; les suivantes sont renumérotées (IA générative : 14 ;
  données et RGPD : 15 ; durcissement et diffusion : 16) (SPEC.md, 5.9 ;
  5.3).

### Questions ouvertes

- Format des messages de contrôle : JSON en tranche 1 ; passer à un
  format compact (CBOR/MessagePack via `serde`) si une mesure le
  justifie.
- Chiffrement de bout en bout consoles ↔ postes : quelle portée en v1,
  et que doit encore voir le relais pour router (6.10, 8.12) ?
- Reprise de la séance par une console jointe quand la console
  responsable ne revient pas (SPEC.md, 6.10) ; aujourd'hui, les consoles
  jointes attendent son retour et les postes tiennent la séance seuls
  jusqu'à son échéance (6.5).

## 1. Séance et salle

### 1.1 Prototype `capture`

Code dans `prototypes/capture/` (jetable). Une même chaîne pour toutes
les plateformes : image brute de l'écran → réduction (fast_image_resize)
→ JPEG (jpeg-encoder), avec la mesure de chaque étape et du CPU. Trois
sources d'images :

| Plateforme | Source | Accord de l'utilisateur |
|---|---|---|
| Wayland | Portail ScreenCast (ashpd), puis flux PipeWire (pipewire-rs) | Demandé par le portail ; jeton de restauration conservé dans `~/.config/surveo-proto/` |
| X11 | Lecture de l'écran racine (x11rb, `GetImage`) | Aucun |
| Windows | Bibliothèque xcap, écran principal | Aucun |

Commande : `surveo-proto-capture [--backend wayland|x11|windows]
[--duration 30] [--width 320] [--continu] [--oublier-jeton]`. La version
Windows est compilée depuis Fedora (cible `x86_64-pc-windows-gnu`,
MinGW) ; elle ne dépend que de bibliothèques présentes sur tout
Windows 10 ou 11.

**Mesures** (29 octobre 2026, miniature de 320 pixels de large, 1 image/s)

| Plateforme | Écran | Par miniature (médiane) | Taille | CPU de l'agent | Coût ajouté au compositeur |
|---|---|---|---|---|---|
| Wayland, COSMIC 1.9 (Fedora 44) | 5120×1440 | réduction 4,4 ms, JPEG 0,2 ms | 4,4 Ko | 0,55 % d'un cœur | environ 1 % d'un cœur |
| Wayland, GNOME 50 (Fedora 44, VM) | 1932×1047 | réduction 1,3 ms, JPEG 0,3 ms | 8,2 Ko | 0,2 % d'un cœur | environ 2 % d'un cœur |
| Wayland, KDE Plasma 6 / KWin 6.7.5 (Ubuntu 26.10, VM) | 2009×1120 | réduction 1,2 ms, JPEG 0,3 ms | 6,5 Ko | 0,2 % d'un cœur | environ 2 % d'un cœur |
| X11 (serveur virtuel Xvfb) | 1920×1080 | lecture 5,2 ms, réduction 1,1 ms | 1,5 Ko | 0,72 % d'un cœur | sans objet |
| Windows (compte administrateur, confirmé avec un compte standard) | 2300×1200 | lecture 37,8 ms, réduction 1,5 ms | 5,2 Ko | 1,77 % d'un cœur | non mesuré |

**Consentement sous Wayland** : au premier lancement, le portail COSMIC
affiche sa fenêtre d'accord ; il délivre alors un jeton de restauration.
Aux lancements suivants, l'accord est obtenu en 3 à 4 ms, sans fenêtre.
Sous GNOME 50 (portail version 5, VM Fedora 44) et sous KDE Plasma 6 /
KWin 6.7.5 (portail version 5, VM Ubuntu 26.10), même résultat : l'accord
est demandé une fois, puis le jeton de restauration est réutilisé sans
fenêtre (28 ms sous GNOME, 26 ms sous KDE, au deuxième lancement). Le
jeton honoré par KWin était le point le plus incertain : il fonctionne.
Le critère « accord demandé une seule fois » est atteint sous COSMIC,
GNOME et KDE.

**Le coût réel est chez le compositeur.** COSMIC n'accepte qu'une
cadence fixe de 60 images/s : une demande de 1 image/s au plus fait
échouer la négociation. Laissé ouvert, le flux lui fait copier l'écran
environ 47 fois par seconde : son CPU passe de 5 % à 33 % d'un cœur,
alors que celui de l'agent reste à 0,6 %. La parade retenue :
**suspendre le flux après chaque miniature et le réactiver à la
seconde suivante** (`set_active` de PipeWire). Le compositeur n'envoie
plus alors que 1,0 image/s, pour environ 1 % d'un cœur. La première
image livrée après le réveil est toujours prise : sinon le flux reste
ouvert de plus en plus longtemps à chaque cycle.

**GNOME et KDE, eux, négocient une cadence à la demande** (format
`0/1 image/s`) : le compositeur n'envoie que les images demandées, et la
suspension du flux n'est donc pas nécessaire (elle reste sans effet
néfaste). Le coût du compositeur pour 1 image/s est d'environ 2 % d'un
cœur (`gnome-shell` comme `kwin_wayland`), l'agent restant à 0,2 %. Seul
COSMIC impose pour l'instant la cadence fixe qui oblige à suspendre le
flux.

**Résultat** : critère atteint sous Wayland (COSMIC, GNOME et KDE), X11
et Windows ; la capture d'une miniature par seconde coûte au plus environ
2,5 % d'un cœur, compositeur compris. Les miniatures réelles pèsent 1,5 à 5 Ko, bien
moins que les 14 à 26 Ko supposés par le prototype `relais` (7.1).

**Limites de la mesure**

- Jeton de restauration vérifié sous COSMIC, GNOME et KDE.
- Mesures GNOME et KDE faites en VM, sur des écrans d'environ 2000×1100
  (plus petits que l'écran COSMIC réel de 5120×1440) : la réduction y est
  logiquement plus rapide. À confirmer sur un écran de pleine taille.
- Le même binaire, compilé sous Fedora 44, tourne tel quel sous Ubuntu
  26.10 (glibc 2.44, `libpipewire-0.3` présent) : il ne dépend que de
  `libpipewire` et de la glibc. Bon signe pour la distribution Linux.
- Sous XWayland, l'écran racine n'est pas lisible (erreur `BadMatch`) :
  attendu, puisque les fenêtres Wayland n'y figurent pas. Le chemin X11
  a été mesuré sur un serveur virtuel, sans carte graphique ; un vrai
  poste X11 reste à mesurer.
- Sous Windows, la mesure détaillée a été faite avec un compte
  administrateur ; un essai avec un compte standard, en session locale,
  donne des performances similaires. Le coût ajouté au gestionnaire de
  fenêtres (DWM) n'est pas mesuré ; la lecture de l'écran (38 ms) pourrait être réduite avec
  l'API de duplication du bureau.
- Un seul écran capturé (l'écran principal) ; les flux PipeWire en
  DMA-BUF ne sont pas traités (COSMIC a fourni une mémoire partagée).

**Premier constat pour le prototype `antivirus`** : sur le poste
Windows de test, l'antivirus (Avast) juge `capture.exe`, non signé,
suspect dès son lancement ; au bout de 50 secondes, son analyse n'a
toujours pas abouti. Sur un poste de salle sans droits
d'administration, personne ne pourrait passer outre : la signature du
code et la réputation de l'exécutable auprès des éditeurs
d'antivirus sont une condition du déploiement, pas un confort.

**À reprendre dans l'implémentation**

- Suspendre le flux PipeWire entre deux miniatures, et ne mesurer le
  coût d'une capture que compositeur compris.
- Conserver le jeton de restauration ; prévoir le cas où le portail
  n'en délivre pas, ou où l'utilisateur retire l'accord (la console doit
  alors afficher que l'écran du poste n'est pas visible).
- Vue en grand (AFF-3, mode focus) : plus grande taille et plus forte
  cadence à la demande, puis retour à la miniature.

### 1.2 Séance minimale

Première tranche de la phase 4 : un trio agent, console et relais intégré,
installable et testable en salle sur un réseau local sans serveur. Code
dans `apps/` et `crates/` (organisation : « Architecture »).

**Règles couvertes** : SALLE-1 à SALLE-4 ; AFF-1, AFF-2 (état et
libellé), AFF-4 ; SEANCE-1, SEANCE-3 à SEANCE-6 ; REJ-1, REJ-4 ; RESTR-1
à RESTR-3, RESTR-5 ; AGENT-1, AGENT-2 ; SEL-1, SEL-2, SEL-5 ; RETOUR-1,
RETOUR-3 à RETOUR-5 ; CONF-1, CONF-3 ; INST-1, INST-3, INST-5, INST-6 ;
DECOUV-1 (niveaux 1 et 3), DECOUV-2 ; RELAIS-1, RELAIS-4. Hors de la
tranche : poste personnel (REJ-2, REJ-3, REJ-5, PERSO), noms d'élèves
(ELEVE), vues liste, mosaïque et focus, plusieurs consoles (SEANCE-2,
MULTI), affichage du mode de déploiement (MODE-2), détection du pare-feu
(RELAIS-6).

**La console tient la séance.** Son cœur (`apps/console/src/engine.rs`)
est synchrone et sans interface : il reçoit les messages du relais, les
gestes de l'enseignant et l'heure courante, et envoie ses commandes par
le relais. L'application Tauri l'appelle et publie à l'interface l'état
complet à chaque changement.

- Ouvrir : la salle choisie et une heure de fin, au plus 4 h plus tard ;
  une seule séance à la fois. La séance est enregistrée
  (`seance.json`) : une console relancée la reprend, sauf si son
  échéance est passée.
- Chaque poste qui se connecte est ajouté à sa salle s'il est nouveau,
  avec le numéro suivant, dans « postes à placer ». S'il appartient à la
  salle de la séance, la console lui envoie aussitôt la séance, et les
  écrans s'ils sont affichés (REJ-1, RESTR-2, RESTR-3).
- Prolonger : nouvelle heure de fin, renvoyée à toute la salle, bornée à
  4 h après l'ouverture ; « Annuler » renvoie l'ancienne heure.
- Clôturer, ou fin d'elle-même à l'heure de fin plus 10 min : la
  commande de fin part vers toute la salle ; le récapitulatif liste les
  postes entrés dans la séance. Un poste connecté est « remis en état »
  quand il annonce n'être plus dans la séance, « injoignable » au bout
  de 5 s sans réponse ; un poste injoignable qui revient (redémarré, ou
  encore dans la séance close, à qui la console renvoie alors la fin)
  passe à « remis en état ».
- Retour poste par poste (RETOUR-1) : une action garde l'identifiant de
  chaque commande envoyée ; au bout de 5 s ou de toutes les réponses, la
  console affiche « Identifier : envoyé à 23 postes · 1 injoignable
  (poste 07) ».

Durées (`apps/console/src/lib.rs`) : séance d'1 h par défaut, 4 h au
plus, marge de 10 min, prolongation de 15 min. Ce sont les propositions
de SPEC.md, 1.11, encore ouvertes.

**L'agent est autonome** (`apps/agent/src/core.rs`). Il démarre toujours
hors séance (RESTR-3). La séance lui arrive avec la durée restante, pas
une heure : il calcule son échéance sur sa propre horloge, insensible à
un décalage avec la console. Il la quitte de lui-même à l'heure de fin
plus la marge, connecté ou non (RESTR-1, RESTR-2). Il ne capture l'écran
que dans une séance dont l'enseignant affiche les écrans, et cesse dès
que la connexion tombe. Il annonce son état (séance, écran) à la
connexion et à chaque changement ; la console s'en sert pour se
resynchroniser. Les restrictions et le journal de remise en état sont
décrits en 2.2.

**Messages** (`crates/surveo-protocol`) :

| Sens | Messages |
|---|---|
| Console → postes | `Session` (séance, enseignant, durée restante, marge), `EndSession`, `Screens` (afficher ou non), `Identify` (numéro, durée) ; chacun avec un identifiant et une adresse : toute la salle, ou des postes |
| Poste → consoles | `Ack` (réponse à une commande), `Status` (séance, état de l'écran : éteint, en attente, affiché, impossible avec son motif) |
| Relais → console | `Roster` (postes connectés), `Online` (poste, salle tirée de son certificat, description), `Offline`, `FromAgent`, `Refused` (connexion refusée et son motif) |
| Poste → relais → console, binaire | miniature JPEG, préfixée par sa nature et, vers la console, par le poste |

**Interface de la console** (`ui/console`) :

- Premier lancement : créer l'établissement (son nom, celui de
  l'enseignant tel que les élèves le verront). Rejoindre un
  établissement par appairage viendra avec le chapitre 6.
- Barre du haut : la salle (et « Nouvelle salle… ») ; « Ouvrir une
  séance », ou la séance en cours avec son heure de fin, le temps
  restant, « Prolonger » et « Clôturer » (confirmation qui énonce la
  portée, RETOUR-4).
- Plan : une grille de places (colonnes × rangées, réglable). On place
  un poste en le glissant, ou en cliquant le poste puis sa place ; une
  place prise donne un échange ; glisser une tuile dans « postes à
  placer » la retire du plan. La tuile porte le numéro, le libellé,
  l'état écrit et son icône (ACCES-4), et la miniature quand les écrans
  sont affichés, ou le motif pour lequel l'écran n'est pas visible.
- Barre d'actions : « Toute la salle (N postes) » sans sélection, ou la
  sélection ; « Identifier ». Le menu court d'une tuile : identifier,
  déplacer, retirer du plan.
- Panneau : décompte des postes par état, récapitulatif de clôture,
  adresses du relais intégré, connexions refusées, paquet
  d'installation de la salle (enregistré par le dialogue du système).
- Retours d'action et erreurs en bas à droite, avec « Annuler » quand
  l'action s'y prête.

**Interface de l'agent** (`ui/agent`) : aucune fenêtre hors séance.
L'indicateur de séance est une barre de 560 × 46 pixels, en haut de
l'écran, toujours au premier plan, sans bordure ; l'élève peut la
réduire (150 pixels) ou la déplacer, pas la fermer. « Identifier »
ouvre au centre de l'écran, pendant 6 s, le numéro de la tuile. Seul cas
de fenêtre hors séance : l'agent sans fichier de rattachement explique
qu'il ne peut pas démarrer.

**Tests** (`cargo test`, une trentaine) : certificats et refus
(`surveo-identity`), trames (`surveo-protocol`), recherche du relais
(`surveo-net`), capture de démonstration (`surveo-platform`), relais
réel avec postes en TLS et console embarquée
(`crates/surveo-relay-core/tests/relay.rs`), moteur de la console
(placement, séance, prolongation bornée, clôture et injoignables, fin
d'elle-même, retour d'« identifier »), et la séance de bout en bout
(`apps/console/tests/seance.rs`) : relais réel, moteur de la console,
agent réel qui trouve le relais par la recherche locale, s'identifie,
rejoint la séance, envoie des miniatures, suit la prolongation et
revient à son état d'origine à la clôture.

**Vérifié dans l'interface réelle** (31 octobre 2026, Fedora 44, écran X
virtuel, console et quatre agents sur le même poste, pilotés au clic) :
découverte des postes par la recherche locale ; placement au clic ;
ouverture : postes « dans la séance » et indicateur « Ce poste est relié
à la séance de M. Durand jusqu'à 10:40. » ; miniatures de démonstration
et capture X11 réelle ; prolongation avec « Annuler » ; « Identifier » et
son retour « envoyé à 3 postes » ; console relancée : séance reprise,
postes reconnectés en 3 s ; agent relancé : hors séance, puis séance
rejointe ; clôture avec un poste arrêté brutalement : « poste 03 :
injoignable, remise en état à son prochain démarrage ou à 11:05 », puis
« 3 postes remis dans leur état d'origine » à son retour.

Deux défauts trouvés ainsi et corrigés : une fenêtre Tauri non
redimensionnable reçoit sous X11 une hauteur minimale de 200 pixels
(l'indicateur est donc redimensionnable, avec un minimum explicite) ; une
variable `WAYLAND_DISPLAY` présente mais vide faisait passer la capture
par le portail de la session Wayland (une variable vide compte désormais
comme absente).

**Limites, à éprouver en salle**

- Windows : agent et console compilés, pas encore lancés. Capture
  Wayland : code du prototype `capture` (1.1), non revérifié dans
  l'agent.
- Sous Wayland, le bureau décide de la place de l'indicateur ; il n'est
  pas forcément au premier plan.
- Une seule console : elle détient la clé de l'établissement et l'état
  des salles. Le plan appartient à la salle (SALLE-2) mais vit dans
  cette console tant que la configuration n'est pas poussée par le
  relais (RECONF-4).
- Qui détient le paquet d'une salle peut y ajouter des postes ; sa
  révocation viendra avec le chapitre 6.
- Une console et des agents sur un même poste : l'agent retient
  l'adresse `127.0.0.1`, inutile ailleurs ; sans conséquence en salle.
- Les applications se compilent seulement après les interfaces
  (`ui/dist`).

## 2. Maîtrise de la classe

### 2.1 Prototype `sans-admin`

Code dans `prototypes/sans-admin/` (jetable). Un seul programme, dont
les commandes suivent la vie d'un agent :

| Commande | Rôle | SPEC.md |
|---|---|---|
| `installer` | Copie l'agent dans le dossier de l'utilisateur et l'inscrit au démarrage de session | INST-1, INST-6 |
| `filtrer bloquer\|autoriser SITES` · `filtrer tout` `[--duree S] [--pac]` | Relève le réglage de proxy d'origine dans un journal, pose le proxy local, filtre jusqu'à la fin prévue, surveille le contournement, puis rétablit le réglage et le compare à l'origine | WEB-1, WEB-2, RESTR-1, RESTR-4, MODE-3 |
| `demarrage` | Lancé à l'ouverture de session : si le journal existe, la séance précédente s'est mal terminée et le réglage d'origine est rétabli | RESTR-3, DEMAR-2 |
| `etat`, `desinstaller` | Diagnostic ; désinstallation complète | INST-5 |

**Réalisation**

- **Proxy de l'utilisateur** : sous Windows, API WinINet
  (`InternetSetOptionW`, options par connexion), qui règle le proxy du
  seul utilisateur sans droits d'administration et prévient les
  applications du changement ; sous Linux, clés `org.gnome.system.proxy`
  par `gsettings`. Le réglage d'origine est relevé en entier (type,
  serveur, exceptions, script de configuration) et restitué tel quel.
- **Journal** : écrit avant de toucher au réglage, effacé après l'avoir
  rétabli. S'il existe au démarrage, la séance précédente s'est mal
  terminée.
- **Démarrage de session** : clé `Run` de l'utilisateur sous Windows,
  fichier dans `~/.config/autostart` sous Linux.
- **Proxy local de filtrage** sur `127.0.0.1`, port choisi au hasard :
  en HTTPS, il ne voit que le nom du site (requête `CONNECT`) ; en HTTP,
  il voit la requête entière et peut répondre par une page.
- **Deux façons de poser le proxy** : proxy fixe, ou script de
  configuration automatique (PAC) servi par l'agent lui-même et qui dit
  « proxy local, sinon connexion directe ».

**Résultats** (29 octobre 2026)

| Vérification | Linux (COSMIC, Fedora 44) | Windows (compte standard) |
|---|---|---|
| Installation et démarrage de session sans élévation | ✅ | ✅ aucune fenêtre UAC |
| Réglage préexistant rétabli à l'identique | ✅ (un vrai proxy automatique préexistant) | ✅ |
| Site HTTPS bloqué | ✅ erreur propre au navigateur | ✅ erreur propre au navigateur |
| Site HTTP bloqué | ✅ page « Accès suspendu » | ✅ page « Accès suspendu » |
| Élève qui coupe le proxy | ✅ détecté en 2 s | ✅ détecté |
| Arrêt brutal, proxy fixe | Plus d'accès au web jusqu'à `demarrage`, qui rétablit l'origine | Idem ; rétabli à la reconnexion |
| Arrêt brutal, script PAC | — | ✅ le web refonctionne aussitôt (connexion directe) |
| Désinstallation | ✅ rien ne reste | ✅ |

Le blocage reste effectif en mode PAC tant que l'agent tourne : un refus
du proxy ne fait pas basculer le navigateur en connexion directe ;
seule l'absence du proxy le fait.

**Enseignements**

1. **Une page explicative n'est possible qu'en HTTP.** Pour un site en
   HTTPS, presque tous aujourd'hui, le proxy ne peut que refuser la
   connexion et le navigateur affiche sa propre erreur. Afficher notre
   page exigerait d'installer un certificat racine, ce qui est hors de
   question. L'agent, lui, sait qu'il vient de bloquer un site : c'est à
   lui d'en prévenir l'élève, par une notification (proposition de
   modification de WEB-2).
2. **Sans droits d'administration, l'élève peut arrêter l'agent.** Avec
   un proxy fixe, le poste n'a alors plus accès au web jusqu'à la
   prochaine ouverture de session, bien au-delà de la séance (contraire à
   RESTR-1). Avec le script PAC, la restriction s'arrête avec l'agent :
   le navigateur se connecte directement. Le mode PAC est donc à retenir
   pour le déploiement sans droits d'administration ; la console signale
   l'arrêt de l'agent comme une sortie de restriction (MODE-3).
3. **Antivirus** : sur le poste de test, Avast bloque l'exécutable non
   signé (il a fallu le désactiver) ; Microsoft Defender ne réagit pas.
   Avast n'est pas installé au lycée de l'utilisateur, mais le risque
   demeure ailleurs (prototype `antivirus`).

**Limites**

- Chrome sous Linux ne lit les réglages GNOME que dans un bureau qu'il
  reconnaît (GNOME, KDE…) ; ailleurs il suit les variables
  d'environnement. Le comportement des navigateurs sous COSMIC et sous
  KDE reste à vérifier un par un.
- Le réglage PAC restant après un arrêt brutal est inoffensif
  (connexion directe), mais il n'est nettoyé qu'au démarrage suivant.
- Un programme qui n'utilise pas le proxy du système (client de jeu,
  certaines applications) n'est pas filtré : le filtrage sans droits
  d'administration ne vaut que pour les navigateurs.

### 2.2 Maîtrise en séance

Deuxième tranche de la phase 4 : l'enseignant cadre l'usage des postes
pendant la séance. Elle s'appuie sur la séance minimale (1.2) et reprend
le prototype `sans-admin` (2.1). Version 0.2.0, protocole 2 : un agent
de la tranche 1 est refusé par la console avec le motif « version
incompatible ».

**Règles couvertes** : MAIT-1, MAIT-2, MAIT-3 (affichage du mode),
MAIT-4 (consignation) ; ECRAN-1 à ECRAN-4 ; WEB-1 à WEB-4 ; APP-1 à
APP-5 ; EXAM-1 à EXAM-3 ; PERSO-3 côté agent ; MODE-1 à MODE-6 (mode
sans droits d'administration) ; RESTR-1 à RESTR-4, DEMAR-2 ; SEL-3,
RETOUR-1 à RETOUR-3. Hors de la tranche : EXAM-4 (rendus, chap. 3),
analyse par l'IA et conversation en examen (chap. 4 et 5), EXAM-5 et
SEL-4 tant qu'il n'y a pas de poste personnel, journal d'audit
consultable (chap. 6 et 8), mode « déployé par l'établissement ».

**Un état déclaratif par poste** (`crates/surveo-protocol`). La console
envoie à chaque poste l'état complet de ses restrictions, `Restrict`
{pause et son message, filtrage web, applications interdites, mode
examen avec sa durée restante et ses sites}, à chaque changement et à
chaque reconnexion, après `Session` ; le poste applique la différence.
Autres messages : `ListApps` et la réponse `Apps`, `CloseApp` ; `Status`
porte en plus l'état du filtrage (éteint, en place, quitté par l'élève,
impossible avec son motif). Un site de liste couvre ses sous-domaines ;
ce que l'enseignant écrit (`https://www.Wikipedia.org/wiki`) est ramené
au nom du site (`wikipedia.org`).

**La console** (`apps/console/src/engine.rs`) garde les restrictions
avec la séance (`seance.json`), chacune en deux couches : la valeur de
toute la salle, et celle des postes d'une sélection. Une action sans
sélection fixe la valeur de la salle, qui vaut aussi pour un poste
rejoignant la séance plus tard (SEL-2) ; avec une sélection, elle ne vise
que ces postes (MAIT-2). Le mode examen est un état de la séance, avec
son heure de fin, au plus tard celle de la séance : raccourcir la séance
le raccourcit, et la console le lève à son heure.

- Chaque action donne son retour poste par poste ; un poste absent est
  « en attente, appliqué à son retour » (RETOUR-1, RETOUR-2). Le retour
  porte « Annuler », qui rétablit l'état d'avant tant qu'aucune autre
  action n'a suivi (RETOUR-3).
- Chaque restriction est consignée dans `journal.jsonl` : qui, quoi,
  quand, salle, séance, postes visés (MAIT-4).
- Les listes de sites et d'applications de l'enseignant sont dans
  `listes.json` (WEB-4, APP-4) ; une liste de sites sert aussi bien
  d'autorisation que de blocage.
- Sorties de restriction (MODE-3, MODE-5) : un poste qui annonce son
  filtrage quitté donne une alerte et un message ; un poste restreint
  qui perd la connexion pendant la séance donne une alerte, complétée
  par l'heure de son retour.

**L'agent** (`apps/agent/src/restrict.rs`) applique les restrictions et
reste autonome : il les garde pendant une coupure (RESTR-2), lève le
mode examen à sa propre échéance, et tout lève en quittant la séance.
Toutes les deux secondes, il vérifie la fin de l'examen, les
applications interdites et le réglage du proxy. Il ignore toute
restriction sur un poste personnel (PERSO-3).

- **Écran en pause** : une fenêtre plein écran par écran, au premier
  plan, qui ne se ferme pas et reprend le premier plan chaque seconde ;
  rien n'est fermé dessous (ECRAN-4). Message par défaut « Écran mis en
  pause par {enseignant}. », ou celui de l'enseignant.
- **Filtrage web** (`webfilter.rs`, repris de `sans-admin`) : proxy
  local sur `127.0.0.1`, réglage de l'utilisateur par script PAC, servi
  par l'agent (MODE-5) ; sous Linux seuls le mode et l'adresse du script
  changent (`gsettings`), sous Windows le réglage WinINet
  (`crates/surveo-platform/src/proxy.rs`). La politique change sans
  toucher au réglage. Un site bloqué en HTTPS est refusé ; en HTTP, une
  page dit pourquoi ; dans les deux cas l'élève reçoit « {site} n'est
  pas accessible pendant la séance de {enseignant}. » (WEB-2), au plus
  une fois par minute pour un même site et toutes les quatre secondes en
  tout. Pendant l'examen, sa liste d'autorisation remplace le filtrage
  du poste, qui revient ensuite.
- **Journal de remise en état** (`remise-en-etat.json`) : le réglage
  d'origine y est écrit avant d'être modifié, et effacé une fois rétabli.
  Au démarrage, avant toute connexion, un journal resté là est rejoué
  (RESTR-3, DEMAR-2). L'agent ne rétablit un réglage que s'il est encore
  le sien : un réglage changé entre-temps par quelqu'un d'autre reste tel
  quel (RESTR-4). Si l'élève remplace le réglage pendant la séance,
  l'agent l'annonce (MODE-3) ; réappliquer le filtrage le repose.
- **Applications** (`crates/surveo-platform/src/apps.rs`) : sous Linux,
  les processus de l'utilisateur, rapprochés des lanceurs `.desktop`
  (nom, exécutable, dossier de l'exécutable, Flatpak), ce qui marche sous
  Wayland comme sous X11 ; sous Windows, les processus de la session et
  leurs fenêtres, nommés par la description de l'exécutable. Les
  programmes du bureau (barre des tâches, gestionnaire de fenêtres…),
  l'agent et sa descendance ne sont jamais listés ni fermés (APP-3). Un
  nom interdit désigne l'exécutable, ou des mots entiers du nom de
  l'application : « minecraft » ferme « Minecraft Launcher ». Fermeture
  polie (`SIGTERM`, `WM_CLOSE`), puis forcée quatre secondes plus tard.
  L'élève reçoit « {application} a été fermée par {enseignant}. », une
  fois par application et par demi-minute.
- **Indicateur** : il énonce les restrictions en cours en mots simples,
  sur une seconde ligne (« Web : seuls quelques sites sont ouverts ·
  Applications interdites : Minecraft ») (MAIT-1) ; en examen, « Séance
  d'examen en cours jusqu'à {heure}. » (EXAM-1).
- **Fenêtres** (`apps/agent/src/main.rs`) : créées et fermées par un fil
  à part, dans l'ordre des demandes. Une création peut prendre plusieurs
  secondes (5 s mesurées dans l'environnement d'essai) et ne retarde ainsi
  ni le proxy, ni les réponses à la console.

**Interface de la console** (`ui/console`) :

- Barre d'actions : « Pause » (ou « Reprendre » si tous les postes visés
  sont en pause), avec messages proposés ; « Plus » : filtrage web,
  applications interdites, applications ouvertes (un seul poste
  sélectionné), mode examen, identifier (SEL-3). Menu court de la tuile :
  mettre en pause ou reprendre, applications ouvertes.
- Bandeaux des restrictions de toute la salle, chacun avec son geste
  pour la lever : mode examen, écrans en pause, filtrage web,
  applications interdites.
- Tuile : marques des restrictions en cours avec leur nom (pause,
  filtrage, applications interdites, filtrage quitté), fond hachuré en
  pause (AFF-2) ; mode de déploiement dans l'infobulle.
- Panneau : mode de déploiement des postes et ce qu'il garantit (MODE-2,
  MODE-6) ; sorties de restriction.
- Échap ferme d'abord la fenêtre d'action ouverte.

**Interface de l'agent** (`ui/agent`) : écran en pause, notification
discrète sous l'indicateur (huit secondes), indicateur sur deux lignes.

**Tests** (`cargo test`, 57) : protocole (politique web, noms de
sites, compatibilité des messages) ; moteur de la console (couches salle
et sélection, poste qui rejoint, retour et annulation, consignation,
postes absents servis à leur retour, examen borné par la séance et levé
à son heure, sorties de restriction, listes) ; agent (journal et
rétablissement, sortie de restriction et réapplication, réglage changé
par ailleurs, arrêt brutal puis démarrage, examen qui remplace puis rend
le filtrage, frein des notifications ; proxy local) ; plateforme
(lanceurs, regroupement des processus, programme réel trouvé puis
fermé) ; et la séance de bout en bout, étendue à la pause, au filtrage
(site refusé, élève prévenu, sortie signalée, origine rétablie), aux
applications interdites (programme réel fermé, élève prévenu), à la
liste des applications ouvertes et au mode examen. Le réglage du proxy y
est simulé (`MemoryProxy`).

**Vérifié dans l'interface réelle** (31 octobre 2026, Fedora 44, écran X
virtuel, console et trois agents sur le même poste ; chaque agent dans
son propre bus D-Bus avec ses réglages `gsettings` à part, le premier
avec un proxy manuel « du service informatique ») : pause d'un poste
avec message, reprise et « Annuler » ; liste d'autorisation sur toute la
salle : script PAC posé par chaque agent, Wikipédia accessible par le
proxy, YouTube refusé, page HTTP explicative, notification à l'élève ;
arrêt brutal d'un agent puis relance : origine rétablie avant la
connexion, puis filtrage reposé ; faux jeu (`minecraft`) fermé dès son
lancement et à chaque relance ; liste des applications ouvertes ; mode
examen : bandeau, indicateur « Séance d'examen en cours », Wikipédia
bloqué ; fin d'elle-même de l'examen puis de la séance, proxy d'origine
de chaque poste rétabli à l'identique ; clôture par-dessus une pause :
écrans de pause et indicateurs retirés.

Trois défauts trouvés ainsi et corrigés : la fenêtre « Applications
ouvertes » redemandait la liste à chaque mise à jour de l'état, en
boucle, ce qui saturait la file du poste au relais et lui a fait perdre
une commande ; le proxy attendait l'affichage de la notification avant
de répondre (5 s) ; une alerte « connexion perdue » restait sans suite
après le retour du poste.

**Limites, à éprouver en salle**

- Windows : proxy WinINet, applications (fenêtres, description de
  l'exécutable, fermeture) et écran en pause compilés, pas encore lancés.
- Sans droits d'administration, la maîtrise est coopérative : un élève
  peut quitter l'écran en pause (Alt+Tab) ; il reprend le premier plan
  chaque seconde. Sous Wayland, le bureau peut ne pas le garder au
  premier plan.
- Linux : seul le réglage GNOME du proxy est posé ; sous KDE (réglage
  `kioslaverc`) et COSMIC, le comportement des navigateurs reste à
  vérifier. Un navigateur réglé sur son propre proxy, ou un programme
  qui ignore celui du système, n'est pas filtré (MODE-6).
- Un agent arrêté proprement (fin de session) ne rétablit pas le
  réglage : le script PAC devenu injoignable laisse passer le web, et le
  démarrage suivant rétablit l'origine.
- En mode PAC, des requêtes de fond des navigateurs vers des sites
  bloqués peuvent donner des notifications sans geste de l'élève : à
  observer en salle.
- Une application interdite est reconnue par son nom ; un jeu lancé
  sous un nom d'exécutable générique (`javaw`) n'est fermé que si
  l'enseignant nomme cet exécutable.
- Une commande perdue par le relais (file d'un poste saturée) n'est pas
  renvoyée avant la reconnexion du poste ; l'état déclaratif rend un
  renvoi périodique possible si le cas se présente.
- Plusieurs écrans : une fenêtre de pause par écran, non vérifié avec
  plusieurs écrans réels.

## 3. Pédagogie

### 3.1 Pédagogie en séance

Troisième tranche de la phase 4 : l'enseignant prépare ses TP et ses
sondages, les conduit en séance, distribue des fichiers et ramasse les
rendus. Elle s'appuie sur les tranches 1 et 2. Version 0.3.0,
protocole 3 : un agent 0.2 est refusé par la console avec le motif
« version incompatible ».

**Règles couvertes** : MODELE-1 à MODELE-4, MODELE-6 ; TP-1 à TP-9 ;
RENDU-1 à RENDU-8 ; DISTRIB-1 à DISTRIB-8 ; SONDAGE-1 à SONDAGE-6 ;
EXAM-4 ; ESPACE-1 (Préparer : modèles de TP et sondages), ESPACE-2,
ESPACE-4 ; SEL-3 ; PANNEAU-1, PANNEAU-3 ; AGENT-3, AGENT-4 ; RETOUR-1,
RETOUR-2, RETOUR-4 (remplacer un TP). Hors de la tranche : tout ce qui
passe par l'IA (MODELE-5, action « aide de l'IA », SONDAGE-7), les noms
d'élèves (ELEVE : rendus et réponses sont rangés par poste, ELEVE-3),
le poste personnel (DISTRIB-9 et PEDA-1 sont prévus dans l'agent mais
non éprouvés), le repli du panneau (PANNEAU-2), la vue liste et ses
critères (« ceux qui n'ont pas rendu »), la conservation (chap. 8).

**Transferts de fichiers** (`crates/surveo-protocol`,
`crates/surveo-relay-core`). Un fichier est proposé (`FileOffer` :
identifiant de l'envoi, nom, taille, empreinte SHA-256), puis tiré par
son destinataire, un morceau de 256 Kio à la fois : `Fetch` demande un
morceau, une trame binaire `Chunk` le porte. Le relais fait passer ces
trames par la file des messages de contrôle, dans l'ordre et dans les
deux sens (seules les miniatures gardent la file « la plus récente ») ;
une console embarquée envoie les siennes par `LocalSender::send_binary`.
Un morceau sans réponse au bout de 10 s est redemandé là où le transfert
en était : les files bornées du relais ne débordent pas, et un transfert
interrompu reprend. L'empreinte est vérifiée à l'arrivée. Tailles
maximales : 50 Mo pour un rendu (RENDU-7), 200 Mo pour un fichier
distribué ou joint.

**Messages** (protocole 3) :

| Sens | Messages |
|---|---|
| Console → postes | `Tp` (TP du poste ou aucun, avec ses étapes et ses fichiers joints), `Files` (tous les fichiers distribués au poste), `Poll` (sondage, la réponse connue du poste, les résultats montrés), `Fetch` (morceau d'un rendu), `Receipt` (rendu rangé, ou refusé avec son motif) |
| Poste → consoles | `Status` porte en plus l'avancement dans le TP (étapes cochées, retard) et les fichiers reçus ; `Fetch` (morceau d'un fichier distribué), `Submit` (rendu à tirer), `Answer` (réponse au sondage) |
| Binaire, dans les deux sens | `Chunk` : identifiant du fichier, position, données |

Comme les restrictions, `Tp`, `Files` et `Poll` sont des états complets,
renvoyés à chaque changement et à chaque reconnexion après `Session` :
un poste qui rejoint la séance plus tard ou revient d'une coupure se
remet à jour seul (TP-2, DISTRIB-4). La console garde donc l'état de la
séance, le relais rien de plus (question ouverte « Report pendant une
déconnexion » : tranchée ainsi pour ces messages).

**La bibliothèque** (`apps/console/src/library.rs`) contient les modèles
de TP (titre, étapes, rendus attendus, fichiers joints) et les sondages,
dans `bibliotheque.json`. Les fichiers joints et distribués sont copiés
dans le magasin de la console (`fichiers/`), nommés par leur empreinte ;
le magasin est vidé de ce que plus rien ne désigne au démarrage et à la
clôture. Un modèle ou un sondage s'exporte en un fichier `.surveo` (JSON,
fichiers joints en base 64), qu'une autre console importe à l'identique,
empreintes vérifiées (MODELE-4). Un sondage lancé en séance y est
enregistré (SONDAGE-6).

**La console** (`apps/console/src/engine/peda.rs`) :

- TP : le lancer en fait une copie (TP-1), rangée avec la séance ; le TP
  de chaque poste suit les deux couches de la tranche 2 (toute la salle,
  sélection), si bien qu'un poste qui arrive reçoit le TP lancé sur toute
  la séance (TP-2). Remplacer le TP d'un poste se confirme dans
  l'interface (TP-4) ; l'arrêter (TP-9) lui envoie « aucun TP ». La
  synthèse compte les postes à chaque étape, ceux qui ont tout fini, les
  retards et les rendus complets (TP-8) ; un poste qui n'a encore rien
  annoncé est compté à la première étape.
- Distribution : chaque fichier distribué l'est à toute la séance ou à
  des postes ; chaque poste reçoit la liste complète des siens et tire
  ceux qui lui manquent. La console sait, par l'état des postes, lesquels
  sont reçus (DISTRIB-4).
- Rendus : un rendu proposé est tiré dans `reception/`, puis rangé dans
  `<dossier des rendus>/<séance>/<TP>/<poste>` (RENDU-6) : dossier de la
  séance « 2026-10-31 14h05 B204 », du TP par son titre, du poste
  « poste 07 (PC-B204-07) » ; il est indexé dans `rendus.json`, puis
  accusé (`Receipt`). Un même nom rendu de nouveau : la version
  précédente est renommée « compte-rendu (14h20m05).odt », la plus récente
  garde le nom (RENDU-5) ; le compteur de la tuile compte les noms. Un
  rendu proposé de nouveau (accusé perdu) est accusé sans être rangé deux
  fois. L'index garde les séances closes : un rendu déposé pendant la
  séance et arrivé après est rangé quand même (RENDU-3, RENDU-8). Le
  dossier des rendus est `Documents/Surveo/Rendus` (ou `DOSSIER/rendus`
  avec `--dossier`) ; la console l'ouvre pour la séance ou pour un poste.
- Sondage : un à la fois, sur toute la séance ou une sélection, avec une
  durée limite facultative à laquelle la console le clôt (SONDAGE-4). Les
  réponses, changeables tant qu'il est ouvert, vivent avec la séance et
  disparaissent à sa clôture (CONSERV-1). Montrés aux élèves, les
  résultats ne sont que des comptes par réponse (SONDAGE-5) ; le détail
  par poste reste dans la console.

**L'agent** (`apps/agent/src/peda.rs`) garde dans `peda.json` son TP
(étapes cochées, début de l'étape en cours), ses rendus en attente et la
liste des fichiers distribués qu'il a écrits :

- TP : l'étape en cours est la première non cochée ; l'élève coche et
  décoche (TP-6). Le même TP renvoyé après une coupure ou un redémarrage
  garde ses étapes (TP-3). L'étape qui dépasse sa durée met le poste « en
  retard » sans rien bloquer, et déclenche une fois son action : ouvrir
  le panneau élève sur ses consignes (TP-7, MODELE-2).
- Fichiers reçus : rangés dans `Documents/Surveo/Séance 2026-10-31
  14h05` de l'élève, sous un nom libre (« cours (2).txt ») : rien n'est
  écrasé (DISTRIB-2). Chaque chemin est noté avant l'écriture ; en fin de
  séance, ces fichiers, et eux seuls, sont retirés d'un poste de salle,
  puis le dossier s'il est vide (DISTRIB-6, DISTRIB-7) ; un fichier
  distribué modifié par l'élève est retiré lui aussi (SPEC.md, 3.9). Au démarrage, ceux d'une séance dont l'échéance est
  passée sont retirés ; ceux d'une séance encore en cours attendent de
  savoir si le poste la rejoint, pour ne pas faire perdre son travail à
  un élève dont le poste a redémarré. L'élève est prévenu de la
  distribution (DISTRIB-3) et, cinq minutes avant la fin, du retrait
  (DISTRIB-8).
- Rendus : au dépôt, l'agent copie le fichier dans son dossier (le
  fichier de l'élève reste en place, et ce qui est rendu est figé à
  l'heure du dépôt), puis le propose ; sans connexion il attend, et part
  au retour de la connexion, même après la séance (RENDU-3). Un rendu
  sans nouvelles de la console est proposé de nouveau toutes les 30 s.
  La zone de dépôt n'existe qu'avec un TP en cours dans la séance
  (RENDU-8).
- Sondage : la fenêtre du sondage s'impose au premier plan tant que
  l'élève n'a ni répondu ni choisi « Répondre plus tard » (AGENT-4) ; une
  réponse donnée pendant une coupure repart quand la console renvoie le
  sondage sans elle.

**Interface de la console** (`ui/console`) :

- Espaces Préparer et Séance dans la barre du haut (ESPACE-1) ; dans
  Préparer, un bandeau rappelle la séance en cours et y ramène
  (ESPACE-4).
- Préparer : modèles de TP (fiches, détail des étapes, modifier,
  dupliquer, exporter, supprimer après confirmation, importer) et leur
  éditeur (étapes ordonnées, consignes en Markdown avec aperçu, durée,
  action en cas de dépassement, fichiers joints choisis par le dialogue
  du système) ; sondages (question, réponses, choix unique ou multiple).
- Barre d'actions de la séance : « Fichier », « TP », « Sondage » à côté
  de « Pause » (SEL-3). Un fichier glissé du bureau sur le plan est
  distribué aux postes visés, sur une tuile à ce poste (DISTRIB-1).
- Panneau : synthèse de chaque TP (barres par étape, retards et
  « Sélectionner les postes en retard », rendus complets, dossier des
  rendus, « Arrêter le TP ») ; fichiers distribués et leur réception ;
  sondage en direct (barres, taux de réponse, détail par poste, clore,
  montrer aux élèves). Le récapitulatif de clôture ouvre les rendus.
- Tuile : « Étape 2/3 · Rendus 1/2 », marques « en retard », « fichiers
  en cours de réception », « a répondu au sondage » ; menu « Ouvrir ses
  rendus ».
- Les consignes en Markdown sont rendues par `ui/shared/markdown.ts` :
  tout est échappé avant la mise en forme, et un lien s'ouvre dans le
  navigateur du poste, jamais dans la fenêtre Surveo.

**Interface de l'agent** (`ui/agent`) : le bouton « Surveo » de
l'indicateur ouvre le panneau élève (AGENT-3), fenêtre ordinaire à
droite de l'écran, qui s'ouvre aussi seule au lancement d'un TP, sans
prendre le premier plan. Il montre le TP (étapes à cocher, consignes de
l'étape en cours, temps indicatif restant ou dépassé, fichiers joints à
ouvrir), la zone de dépôt (glisser un fichier sur la fenêtre, ou
« Choisir un fichier… ») avec l'état de chaque rendu (« en attente
d'envoi : la connexion avec l'enseignant est interrompue », « reçu par
l'enseignant à 14:32 »), les fichiers reçus et leur dossier, le sondage
et ses résultats, et à la fin le message de TP-9. Hors séance, il
disparaît, sauf pour annoncer la fin du TP. Les fichiers s'ouvrent par
l'application habituelle du poste (`surveo_platform::files::open_path`).

**Tests** (`cargo test`, 91 dont 44 exports de types) : transferts
(trames de morceaux, relais réel dans les deux sens, ordre conservé) ;
fichiers (noms sûrs, jamais d'écrasement, empreintes) ; bibliothèque
(modèle vérifié, dupliqué, exporté puis importé à l'identique sur une
autre console, export abîmé refusé, ménage du magasin) ; console (TP
lancé sur la salle puis reçu par un poste qui arrive, modèle modifié
sans effet sur le TP lancé, remplacement et arrêt, synthèse ; rendus
tirés en plusieurs morceaux, rangés par séance, TP et poste, versions,
accusé perdu, trop volumineux, rendu arrivé après la clôture, reprise
d'un transfert ; distribution ciblée puis à toute la séance, morceau
servi, fichier non destiné ; sondage en direct, résultats sans nom,
clôture à la durée limite) ; agent (étapes, retard et son action une
seule fois, TP retrouvé après redémarrage, arrêt ; fichiers sans
écrasement, avertissement de fin, retrait en fin de séance et au
démarrage suivant d'un poste éteint ; rendu pendant une coupure puis
après la fin de la séance, accusé seulement à la réception, zone de
dépôt fermée ; refus d'un rendu trop gros ; sondage au premier plan,
réponse renvoyée après une coupure) ; et la séance de bout en bout,
étendue au TP avec un fichier joint de 600 Ko, à l'étape cochée vue de la
console, à la distribution, au rendu, au sondage et au retrait des
fichiers à la clôture.

**Vérifié dans l'interface réelle** (31 octobre 2026, Fedora 44, écran X
virtuel, console et deux agents sur le même poste, pilotés au clic) :
modèle créé dans Préparer (consignes en Markdown et aperçu, durée d'une
minute, consignes au dépassement, fichier joint de 700 Ko choisi par le
dialogue) ; séance ouverte, TP lancé sur toute la salle : panneau élève
ouvert seul, fichier joint reçu, tuiles « Étape 1/2 · Rendus 0/1 » ;
étape cochée chez l'élève et vue aussitôt dans la console ; retard après
une minute (tuile, synthèse, « temps indicatif dépassé » chez l'élève) ;
rendu par « Choisir un fichier… », rangé dans « 2026-10-31 16h54 B204 /
Adressage IPv4 / poste 01 (fixeolive) », accusé chez l'élève ;
distribution par le dialogue, reçue sur 2/2, « cours (2).txt » à côté du
« cours.txt » de l'élève ; sondage au premier plan, une réponse et un
« plus tard », résultats en direct, détail par poste, résultats montrés
sans nom ; « Ouvrir » un fichier reçu et « Ouvrir les rendus » ; clôture :
fichiers distribués retirés, fichier de l'élève intact, dossier vide
supprimé, « Séance terminée. Vos rendus envoyés ont bien été reçus. » ;
console arrêtée brutalement pendant un TP, rendus déposés pendant la
coupure (« en attente d'envoi »), console relancée : séance reprise,
rendus arrivés seuls, deux versions gardées, accusés à ce moment-là ;
agent redémarré en plein TP : étapes et rendus retrouvés, panneau non
rouvert.

**Éprouvé sous Windows** par l'utilisateur (31 octobre 2026) : la
version 0.3.0 fonctionne.

Cinq défauts trouvés ainsi et corrigés : les barres des résultats du
sondage avaient une largeur nulle dans le panneau ; une réponse donnée
dans la fenêtre du sondage n'était pas cochée dans le panneau élève ; la
liste « Si dépassement » coupait « Afficher les consignes » ; le pied des
tuiles coupait « Étape 1/2 » en deux ; la confirmation de clôture ne disait
pas que les fichiers distribués seraient retirés.

**Limites, à éprouver en salle**

- Le glisser-déposer d'un fichier du bureau sur le plan de la console
  n'a pas été éprouvé (pas de gestionnaire de fichiers dans l'écran
  virtuel) ; le fichier est lu en mémoire par l'interface, 200 Mo au
  plus.
- Débit : un morceau à la fois par transfert. Sur le réseau local c'est
  largement suffisant ; à mesurer avec un relais hébergé (latence), où
  une fenêtre de quelques morceaux pourrait être utile. La console sert
  tous les postes d'une distribution : 30 postes × 50 Mo, c'est 1,5 Go à
  envoyer depuis le poste de l'enseignant.
- Un élève peut retirer lui-même un fichier distribué ou le déplacer :
  Surveo ne retire que les chemins qu'il a écrits. Un fichier distribué
  modifié est retiré en fin de séance : l'élève en est prévenu cinq
  minutes avant.
- Sous Wayland, comme l'indicateur, le panneau et le sondage sont placés
  par le bureau.
- Dans l'environnement d'essai (bus D-Bus privé), l'agent met une
  vingtaine de secondes à afficher ses fenêtres, le temps que le portail
  du bureau, injoignable, ne réponde pas ; à vérifier sur une vraie
  session.
- Pas de conservation limitée des rendus (CONSERV-2, chap. 8) : ils
  restent tant que l'enseignant ne les supprime pas.

## 4. Communication

### 4.1 Communication en séance

Quatrième tranche de la phase 4 : messages, conversation, demande d'aide
et diffusion d'écran. Elle s'appuie sur les tranches 1 à 3. Version
0.4.0, protocole 4 : un agent 0.3 est refusé par la console avec le
motif « version incompatible ».

**Règles couvertes** : MSG-1 à MSG-5 ; CHAT-1 à CHAT-6 ; AIDE-1 à
AIDE-4 ; DIFF-1 à DIFF-6 ; AFF-2 (demande d'aide) ; SEL-3 (message),
SEL-5 (conversation) ; PANNEAU-1 (aide, diffusion, conversations) ;
ESPACE-1 (messages prédéfinis) ; AGENT-3, AGENT-4 (message) ; EXAM-2
(la conversation reste possible en examen) ; RETOUR-2 (messages en
attente). COMM-1, COMM-2 et DIFF-4 sont prévus dans l'agent et testés,
mais pas éprouvés faute de poste personnel. Hors de la tranche : mode
projection (PROJ), repli du panneau (PANNEAU-2), noms d'élèves (ELEVE).

**Messages** (protocole 4) :

| Sens | Messages |
|---|---|
| Console → postes | `Message` (texte, fichier distribué auquel il renvoie), `Chat` (lignes à ajouter à la conversation, ou toute la conversation à la reconnexion), `Help` (rang de la demande d'aide, ou « prise en compte »), `Cast` (diffusion reçue, diffusion dont le poste est la source, ou aucune) |
| Poste → consoles | `Status` porte en plus la demande d'aide en cours et le partage de l'écran (éteint, accord demandé, en cours, refusé, impossible) ; `Say` (ligne de l'élève) |
| Binaire | `Cast` : identifiant de la diffusion et image JPEG, de la source vers la console, puis de la console vers les postes |

Une ligne de conversation porte son ancienneté, pas une heure : le poste
en tire l'heure affichée sur sa propre horloge, comme pour la séance.

**Le relais** (`crates/surveo-relay-core`) reste sans état : une image
de diffusion lui arrive une seule fois de la console, avec la liste des
postes visés (`encode_fanout_frame`), et il la remet à chacun. Comme
pour les miniatures, il ne garde pour chaque destinataire que la plus
récente : un poste lent saute des images au lieu d'en accumuler. Ce
qu'un poste envoie, texte ou image, ne va qu'aux consoles (CHAT-2).

**La console** (`apps/console/src/engine/comm.rs`) tient la
communication avec la séance (`seance.json`, effacé à la clôture :
CHAT-6, DIFF-5) :

- Messages : envoyés à la sélection ou à toute la séance, acquittés
  poste par poste ; un message non acquitté reste en attente et repart
  au retour du poste, tant que la séance est ouverte (MSG-5). Le retour
  dit « Message : envoyé à 23 postes · 1 en attente (poste 07), remis à
  son retour », et le panneau garde les messages en attente (RETOUR-2).
  Le fichier auquel renvoie un message doit avoir été distribué à tous
  les postes visés (MSG-3). Chaque message entre aussi dans la
  conversation des postes, pour être relu. Messages prédéfinis dans la
  bibliothèque (`bibliotheque.json`, MSG-4).
- Conversation : un fil par poste, et les lignes écrites à toute la
  séance (annonces, messages à toute la salle), qui entrent dans le fil
  de chaque poste, y compris d'un poste qui rejoint la séance plus tard
  (CHAT-3). La ligne d'un élève lui est renvoyée, ce qui lui confirme sa
  réception ; une ligne proposée de nouveau après une coupure n'est pas
  ajoutée deux fois. L'élève est limité par son agent (CHAT-5) ; la
  console écarte en plus ce qui dépasse 500 caractères ou 10 lignes par
  30 s. Les lignes non lues sont comptées par poste ; répondre, ou ouvrir
  la conversation, les marque lues.
- Demandes d'aide : la file, dans l'ordre d'arrivée (AIDE-2), est
  enregistrée avec la séance ; chaque poste reçoit son rang quand il
  change. « Traité » lève la demande (AIDE-3) et la note comme traitée :
  un poste qui l'annonce encore, faute d'avoir reçu la nouvelle, ne
  rentre pas dans la file. Une demande absente de l'état du poste a été
  annulée par l'élève.
- Diffusion : une seule à la fois, l'écran de l'enseignant ou celui d'un
  poste (DIFF-3), vers la sélection ou toute la séance ; en lancer une
  autre la remplace. La source d'un écran de poste reçoit `Cast` avec
  `send`, et le nom de l'enseignant qui le montre. Un refus de l'élève
  ou une capture impossible arrête la diffusion et le dit à
  l'enseignant. La zone diffusée de l'écran de l'enseignant (fractions
  de sa largeur et de sa hauteur) est rangée avec la diffusion.

**L'application de la console** (`apps/console/src/main.rs`) capture
l'écran de l'enseignant tant qu'il le diffuse, avec la capture de
`surveo-platform` en mode diffusion : 1600 pixels de large, 4 images/s
au plus, une image inchangée renvoyée seulement toutes les deux
secondes, la zone appliquée avant la réduction (SPEC.md, 4.9). Sous
Wayland, l'accord est demandé par le portail puis retenu
(`jeton-capture.txt`). L'image d'un poste diffusé est réémise vers les
autres postes et donne aussi sa miniature à la tuile, une par seconde.
La dernière image, pour l'aperçu, est servie à l'interface par le
protocole `cast` (pas de base 64), annoncée par l'événement
`cast-frame`.

**L'agent** (`apps/agent/src/comm.rs`) n'écrit rien sur le poste : la
console lui renvoie sa conversation s'il redémarre.

- Message : au premier plan (AGENT-4), une seule fois même renvoyé ;
  « J'ai compris » le referme (MSG-2). Le fichier auquel il renvoie
  s'ouvre depuis le message, ou depuis la conversation (MSG-3).
- Conversation : les limites de CHAT-5 (500 caractères, 5 messages par
  30 s) sont tenues ici, avec le message de SPEC.md ; une ligne écrite
  pendant une coupure part au retour de la connexion, et reste « envoi
  en attente » jusqu'à sa confirmation. Un nouveau message de
  l'enseignant donne une notification discrète et une pastille sur
  l'indicateur (CHAT-4).
- Aide : un identifiant de demande dans l'état du poste ; l'élève voit
  son rang, puis « M. Durand a pris en compte votre demande » (AIDE-4).
- Diffusion reçue : fenêtre ordinaire, que l'élève agrandit, réduit ou
  ferme ; fermée, l'indicateur propose « Voir la diffusion » tant
  qu'elle dure (DIFF-2, DIFF-6). Images servies à la fenêtre par le
  protocole `cast`.
- Écran du poste diffusé : la capture des miniatures cède la place à la
  capture de diffusion (sous Wayland, une seule capture à la fois
  reprend l'accord retenu), puis revient à l'arrêt. L'indicateur le dit
  pendant toute la diffusion : « M. Durand montre votre écran à la
  classe. » (DIFF-3). Sur un poste personnel, une fenêtre demande
  l'accord de l'élève à chaque diffusion ; sans accord, rien ne part
  (DIFF-4). Une capture qui échoue n'est pas relancée en boucle.

**Interface de la console** (`ui/console`) :

- Barre d'actions : « Message » à côté de « Pause » (SEL-3), avec les
  messages prédéfinis, un fichier distribué auquel renvoyer, et
  « Enregistrer comme prédéfini ». « Plus » : « Diffuser mon écran » (ou
  l'arrêter). L'écran d'un poste se montre à la classe depuis sa vue en
  grand (4.2).
- Bandeau de la diffusion en cours, avec « Arrêter la diffusion » et le
  nombre de postes qui la reçoivent.
- Panneau : demandes d'aide dans l'ordre, avec depuis quand, « Traité »
  et « Écrire » ; diffusion avec son aperçu, la zone à tracer dessus et
  « Tout l'écran » ; messages en attente ; conversations (la plus
  récemment active d'abord, non lus marqués), fil d'un poste ou de toute
  la séance.
- Tuile : main levée avec le rang, message non lu, écran montré ; menu
  court : « Conversation », « Demande d'aide traitée », « Voir en
  grand » (SEL-5, 4.2), « Arrêter de montrer son écran ». Le menu s'ouvre vers la droite, pour ne
  pas sortir du plan à la première colonne.
- Préparer : « Messages prédéfinis » (ajouter, modifier, supprimer).
- La confirmation de clôture dit que la diffusion s'arrête et que les
  conversations seront effacées.

**Interface de l'agent** (`ui/agent`) : l'indicateur (680 pixels de
large) porte « Aide » (« Rang 2 » pendant l'attente), la pastille des
messages non lus sur « Surveo », « Voir la diffusion », et la ligne du
partage de l'écran. Le panneau élève gagne l'aide et la conversation.
Fenêtres `#message`, `#cast` et `#consent`.

**Tests** (`cargo test`, 123, et une mesure ignorée par défaut) :
protocole (trames de diffusion vers plusieurs postes) ; relais réel
(une image remise aux seuls postes visés, la plus récente seulement pour
un poste lent, écran d'un poste monté vers la console ; aucun message
d'un poste ne parvient à un autre, même déguisé en commande) ;
plateforme (zone qui garde ses proportions, image inchangée retenue) ;
console (message aux présents puis à l'absent à son retour et une seule
fois, fichier non distribué à tous refusé, conversations privées et
annonces, poste qui arrive, débit, effacement à la clôture ; file d'aide
dans l'ordre, la première traitée sans toucher la seconde, annulation,
rang renvoyé après reconnexion ; diffusion de l'enseignant en une trame,
zone bornée, poste qui arrive, arrêt ; écran d'un poste réémis vers les
autres, remplacement, refus de l'élève, fin à la clôture ; messages
prédéfinis) ; agent (message affiché une fois, conversation pendant une
coupure puis confirmée, limites, notification, aide, accord du poste
personnel demandé à chaque diffusion, fenêtre fermée puis diffusion
arrêtée) ; et la séance de bout en bout, étendue au message, à la
conversation, à la demande d'aide, à la diffusion de l'enseignant, au
partage de l'écran du poste (puis retour des miniatures) et à la
clôture.

**Mesure de la diffusion** (`measure_cast_to_30_stations`, 2 novembre
2026, version optimisée, sur le poste de développement) : relais réel,
30 postes en TLS, 4 images/s de 200 Ko pendant 10 s : 1200 images sur
1200 remises, 1 ms de latence moyenne, 23,4 Mo/s (187 Mbit/s) en sortie
du relais, 3 % d'un cœur pour le relais et les 30 postes simulés. Voir
« Dimensionnement ».

**Vérifié dans l'interface réelle** (2 novembre 2026, Fedora 44, écran X
virtuel avec le gestionnaire de fenêtres xfwm4, console et deux agents
sur le même poste, pilotés au clic) : demande d'aide des deux postes,
rangs sur les indicateurs, file dans le panneau et main levée sur les
tuiles, première demande traitée (« M. Durand a pris en compte votre
demande ») et la seconde passée au rang 1 ; message prédéfini enregistré
puis envoyé, au premier plan sur les deux postes avec le nom de
l'enseignant, et dans les conversations ; ligne de l'élève reçue et
confirmée, marque sur la tuile, réponse de l'enseignant, notification et
pastille chez l'élève ; diffusion de l'écran de l'enseignant (capture
X11 réelle) reçue par 2/2, fenêtre fermée puis rouverte par « Voir la
diffusion », zone tracée sur l'aperçu, agrandie et lisible chez l'élève ;
écran du poste 01 montré à la classe, indicateur « M. Durand montre
votre écran à la classe. », reçu par le poste 02 ; clôture : fenêtres
retirées, `seance.json` effacé ; message envoyé à un poste arrêté
brutalement (« 1 en attente (poste 02), remis à son retour »), reçu à
son redémarrage.

Quatre défauts trouvés ainsi et corrigés : deux verrous pris dans une
même expression (`status()` de l'agent) bloquaient l'agent ; le menu
court de la tuile de la première colonne sortait du plan ; une
conversation ouverte restait affichée dans la séance suivante ; la
confirmation de clôture ne disait pas que la diffusion s'arrête et que
les conversations sont effacées.

**Limites, à éprouver en salle**

- Windows : agent et console compilés, la diffusion et la capture de
  l'écran de l'enseignant pas encore lancées sous Windows. Wayland : la
  capture de diffusion reprend le code de 1.1, non revérifiée.
- Débit : 4 images de 1600 pixels par seconde vers 30 postes, c'est
  jusqu'à 187 Mbit/s si chaque image pèse 200 Ko (écran qui change
  sans cesse) ; un réseau à 100 Mbit/s sature alors, et les postes
  sautent des images. Un écran immobile ne repart que toutes les deux
  secondes. La taille réelle des images d'un bureau est à mesurer en
  salle ; une cadence adaptée au réseau pourrait suivre.
- L'écran d'un poste diffusé passe par la console, qui le réémet : avec
  un relais hébergé, il traverserait deux fois le lien de la console.
- Les notifications de l'agent gardent l'icône du cadenas, même pour un
  message de l'enseignant.
- Dans l'environnement d'essai, les fenêtres de l'agent mettent une
  vingtaine de secondes à s'afficher (portail injoignable, comme en
  3.1).
- Mode projection (PROJ-2 : conversations masquées) pas encore fait.

### 4.2 Voir un écran en grand

Huitième tranche de la phase 4, ajoutée le 5 novembre 2026 avant
« Plusieurs consoles sur une séance ». Version 0.8.0, protocole 8 : les
agents 0.5 à 0.7 se mettent à jour par la console 0.8 (7.5).

**Règles couvertes** : FOCUS-1 à FOCUS-7 ; AFF-3 (mode focus) ; SEL-5
(« Voir en grand » dans le menu de la tuile) ; critères 9 à 11 du
chapitre 4 de SPEC.md. FOCUS-8 attend le mode projection (PROJ), pas
encore fait. Les noms des élèves (ELEVE) n'existant pas encore, la vue
nomme le poste par son numéro et son libellé.

**Principe** : la vue en grand est une diffusion vers la seule console.
L'agent capture son écran en mode diffusion (1600 pixels, 4 images/s,
comme pour DIFF-3) et envoie les images à la console, qui les montre
sans les réémettre. « Montrer à la classe » ne change que l'identifiant
porté par les images de la capture en cours : elles partent alors aussi
vers les élèves, sans relancer la capture (sous Wayland, sans repasser
par le portail). Un seul poste vers la console : 4 images/s de 200 Ko
au plus, 6,4 Mbit/s.

**Protocole 8** (`crates/surveo-protocol`) : `Command::Focus { session,
focus }`, l'identifiant de la vue en grand ou aucun. Les images
reviennent en trames `Cast` qui portent cet identifiant. Un échec de la
capture passe par `screen` dans `Status` (`ScreenState::Unavailable`),
comme pour les miniatures : c'est la vue de l'écran (PERSO-1), pas un
partage. La vue est un bail : la console la renvoie toutes les
`FOCUS_RENEW_MS` (3 s), le poste l'abandonne sans nouvelle pendant
`FOCUS_LEASE_MS` (10 s).

**L'agent** (`apps/agent/src/core.rs`) : `Capturing::Focus(id)`, entre
`Share` et `Thumbs` dans `sync_capture`, que la couche « écrans » soit
affichée ou non. Passer de `Focus` à `Share`, ou l'inverse, garde la
capture et ne change que l'identifiant. Rien ne s'affiche chez l'élève
(FOCUS-5). Le bail échu, une coupure du lien ou la sortie de la séance
ramènent aux miniatures.

**La console** (`apps/console/src/engine/comm.rs`) : une vue en grand au
plus, état de l'affichage hors de `seance.json` (`open_focus`,
`close_focus`). Le bail est renouvelé par `tick`, la vue renvoyée au
retour du poste par `comm_resync`. Une image qui porte l'identifiant de
la vue va à la vue sans être réémise ; une image de la diffusion d'un
poste vu en grand va aux deux (`StationFrame`). `start_cast` refuse
l'écran d'un poste dont la vue n'est pas ouverte (FOCUS-4). La vue se
ferme à la clôture, et quand le poste annonce une autre séance ; elle
reste ouverte pendant la diffusion et à son arrêt (FOCUS-6). Un poste
déconnecté garde sa vue, qui l'attend. L'application
(`apps/console/src/main.rs`) sert la dernière image par le protocole
`focus` (autorisé dans la politique de sécurité des contenus, comme
`cast`), annoncée par l'événement `focus-frame` ; la tuile en tire sa
miniature une fois par seconde.

**Interface de la console** (`ui/console`) : `Focus.svelte` prend la
place du plan dans l'espace Séance. En-tête : « Retour au plan » (et
Échap), poste et libellé, « Taille réelle » ou « Ajuster »
(`naturalWidth / devicePixelRatio` : un pixel de l'image par pixel de
l'écran, avec défilement), « Montrer à la classe » ou, pendant la
diffusion, « Arrêter la diffusion » et « Montré à la classe · 1/1
poste ». Poste déconnecté, écran non visible, accord de l'élève attendu
(poste personnel) : la vue le dit à la place de l'image. Tuile :
double-clic, et « Voir en grand » dans le menu (« Arrêter de montrer son
écran » pendant la diffusion). Barre d'actions : « Voir en grand » quand
un seul poste de la séance est sélectionné.

**Tests** (`cargo test`, 175, et une mesure ignorée par défaut) :
console (vue ouverte, image de la vue non réémise, bail renouvelé avec
le même identifiant, diffusion refusée hors de la vue puis montrée
depuis la vue, vue fermée pendant la diffusion qui continue, une vue en
remplace une autre, rien vers un poste déconnecté et renvoi à son
retour, fermeture quand le poste annonce une autre séance et à la
clôture) ; séance de bout en bout avec un vrai agent (images de la vue
en grand, élève non averti, diffusion depuis la vue, vue en grand
reprise à l'arrêt de la diffusion, miniatures reprises à la fermeture,
et bail échu : sans renouvellement, le poste revient de lui-même aux
miniatures, entre 6 et 15 s après le dernier renouvellement).

**Vérifié dans l'interface réelle** (5 novembre 2026, Fedora 44, écran X
virtuel de 1920 × 1080 avec xfwm4, console et deux agents, l'un avec un
écran factice, l'autre avec la capture X11 réelle, pilotés au clic) :
vue en grand ouverte par double-clic (couche « écrans » masquée), par le
menu de la tuile et par la barre d'actions ; « Taille réelle » à 640
pixels pour l'écran factice, à 1600 pixels avec défilement pour la
capture réelle ; rien de changé sur l'indicateur de l'élève ; « Montrer
à la classe » : bandeau « reçue par 1/1 », « M. Durand montre votre
écran à la classe. » chez l'élève, fenêtre de diffusion chez l'autre
poste ; vue fermée pendant la diffusion, qui continue ; Échap ramène au
plan ; vue fermée, les miniatures reviennent sur les tuiles ; « Plus »
ne propose plus « Montrer l'écran d'un poste ». Un défaut trouvé ainsi
et corrigé : la politique de sécurité des contenus de la console
n'autorisait que les images du protocole `cast`.

**Limites, à éprouver en salle**

- Le passage de la vue en grand à la diffusion sans relancer la capture
  n'est vérifié que par le code : sous X11 la relance ne se voit pas, et
  le cas Wayland (portail) n'a pas été essayé.
- Windows : pas encore lancé.
- Une vue en grand par console. Avec plusieurs consoles sur une séance,
  chacune a la sienne : le poste tient un bail par console et ne capture
  qu'une fois pour toutes (6.5).

## 5. IA

### 5.1 Prototype `classifieur`

Code dans `prototypes/classifieur/` (jetable). Le modèle étudié est le
classifieur de harcèlement et de détresse de la version précédente :
CamemBERT de base affiné sur 4 classes (neutre, toxique, détresse,
harcèlement), 443 Mo en float32.

| Élément | Rôle |
|---|---|
| `export/export.py` | Convertit le modèle en ONNX, fusionne les couches d'attention, quantifie les poids en INT8 ; produit aussi une variante au format ORT et une variante limitée aux opérateurs ONNX standard |
| `export/evaluate.py` | Mesure la qualité de chaque conversion sur la partie de validation du corpus d'entraînement (5 170 phrases), reconstituée à l'identique ; écrit `models/eval.jsonl` pour le banc Rust |
| `classifieur` (Rust) | Banc : découpage en jetons, inférence par ONNX Runtime ou par tract (`--backend`), temps par phrase, mémoire, accord avec PyTorch ; ou classement des phrases passées en argument |
| `dist.sh`, `mesurer.bat` | Assemblage des distributions Linux et Windows ; série de mesures à lancer sur un poste Windows |

Les modèles, le moteur téléchargé et les distributions ne sont pas
versionnés : `eval.jsonl` reprend des phrases du corpus.

**Réalisation**

- **Export** : l'exportateur classique de PyTorch (`dynamo=False`), avec
  l'attention « eager ». Avec l'exportateur récent, le graphe d'attention
  prend une forme que l'optimiseur d'ONNX Runtime ne sait pas fusionner.
  Une fois fusionné, le graphe compte 12 opérateurs `Attention`, 24
  `SkipLayerNormalization` et 12 `BiasGelu`.
- **Quantification** dynamique INT8, par canal, de toutes les
  multiplications de matrices et de la table des plongements : 111,5 Mo.
  Les poids sont réduits à 7 bits (`reduce_range`), pour avoir
  des résultats justes sur un processeur sans VNNI (enseignement 3).
- **Découpage en jetons** : crate `tokenizers`, qui lit le
  `tokenizer.json` de l'entraînement. Le remplissage à 128 jetons qu'il
  contient doit être désactivé : il triplerait le coût d'une phrase
  seule. Les expressions régulières sont en Rust pur (`fancy-regex`) :
  aucun code C à compiler pour Windows. Le découpage est identique à
  celui de Python : le banc Rust et `evaluate.py` font les mêmes
  prédictions.
- **ONNX Runtime** : crate `ort` 2.0.0-rc.15 en chargement dynamique. La
  bibliothèque officielle 1.31.1 est livrée à côté de l'exécutable
  (`onnxruntime.dll`, 17,3 Mo, signée par Microsoft ;
  `libonnxruntime.so`, 29,3 Mo). Le même code sert sous Linux et sous
  Windows, et la compilation croisée par mingw n'a pas à lier ONNX
  Runtime.
- **tract**, moteur écrit en Rust, pour comparaison (fonctionnalité
  Cargo `tract`) : il ne connaît pas les opérateurs fusionnés d'ONNX
  Runtime et lit une variante non fusionnée (`model-int8-std.onnx`), avec
  un lot fixé à 1.

**Qualité** : partie de validation, 5 170 phrases.

| Modèle | Taille | Exactitude | F1 macro | Rappel détresse | Rappel harcèlement | Rappel toxique | Accord avec PyTorch |
|---|---|---|---|---|---|---|---|
| PyTorch, float32 | 443 Mo | 93,58 % | 95,50 % | 99,63 % | 98,65 % | 91,08 % | — |
| ONNX, float32 | 443 Mo | 93,58 % | 95,50 % | 99,63 % | 98,65 % | 91,08 % | 100 % |
| ONNX, INT8 sur 7 bits (retenu) | 111,5 Mo | 93,17 % | 95,20 % | 98,90 % | 98,50 % | 89,88 % | 98,53 % |
| ONNX, INT8 sur 8 bits, processeur avec VNNI | 111,5 Mo | 92,92 % | 95,00 % | 98,90 % | 98,05 % | 89,22 % | 98,16 % |
| ONNX, INT8 sur 8 bits, processeur sans VNNI | 111,5 Mo | 43,09 % | — | 0 % | 16,17 % | 0 % | 43,35 % |
| ONNX, poids non signés (UINT8) | 111,6 Mo | 93,33 % | 95,32 % | 98,90 % | 98,50 % | 89,66 % | 98,30 % |

**Performances** (30 octobre 2026) : Linux, Intel i9-13900K, un fil
d'exécution sauf mention, phrases de 18,4 jetons en moyenne. Le cœur
« E » (4,3 GHz, plus simple) sert d'approximation d'un poste modeste.
Les lignes INT8 ont été mesurées avec les poids sur 8 bits ; ceux sur
7 bits passent par les mêmes calculs et donnent les mêmes temps (10,0 ms
en médiane, 228 Mo). Les poids non signés coûtent 17 ms en médiane.

| Configuration | Médiane | p95 | Maximum | Phrase de 128 jetons | Mémoire (pic) | Chargement |
|---|---|---|---|---|---|---|
| ONNX Runtime, INT8, cœur P | 10,0 ms | 17,2 ms | 58,6 ms | 57 ms | 225 Mo | 130 ms |
| ONNX Runtime, INT8, 4 cœurs P | 4,8 ms | 8,3 ms | 26,7 ms | — | 225 Mo | 139 ms |
| ONNX Runtime, INT8, cœur E | 29,3 ms | 57,4 ms | 212 ms | 211 ms | 224 Mo | 225 ms |
| ONNX Runtime, INT8 au format ORT sans pré-empaquetage, cœur P | 13,8 ms | 21,3 ms | 58 ms | — | 181 Mo | 73 ms |
| ONNX Runtime, float32, cœur P | 28,5 ms | 47,4 ms | 138 ms | — | 662 Mo | 463 ms |
| tract, INT8, cœur P (300 phrases) | 169 ms | 205 ms | 403 ms | — | 263 Mo | 425 ms |

**Sur disque**, avec ONNX Runtime : 137,5 Mo sous Windows (modèle
111,5, moteur 17,3, vocabulaire 2,4, exécutable 6,3) et 147,6 Mo sous
Linux (moteur 29,3, exécutable 4,4). tract porterait l'exécutable à
30 Mo.

**Poste Windows** (30 octobre 2026) : AMD Ryzen 7 5800XT (Zen 3,
8 cœurs, AVX2 sans VNNI), 16 Go, Windows 11, compte standard. Le
runtime Visual C++ est présent dans `System32`.

| Configuration | Médiane | p95 | Maximum | Mémoire (pic) | Chargement | Exactitude |
|---|---|---|---|---|---|---|
| ONNX Runtime, 7 bits, 1 fil | 14,9 ms | 28,3 ms | 103 ms | 188 Mo | 193 ms | 93,17 % ✅ |
| ONNX Runtime, 7 bits, 2 fils (1 000 phrases) | 9,5 ms | 22,6 ms | 72,9 ms | 188 Mo | 197 ms | 93,60 % ✅ |
| ONNX Runtime, poids non signés, 1 fil (1 000 phrases) | 17,5 ms | 34,6 ms | 118 ms | 188 Mo | 195 ms | 93,40 % ✅ |
| ONNX Runtime, 8 bits, 1 fil | 14,8 ms | 28,1 ms | 101 ms | 188 Mo | 194 ms | 43,09 % ❌ |
| ONNX Runtime, 8 bits, 2 fils (1 000 phrases) | 8,3 ms | 15,1 ms | 48,7 ms | 188 Mo | 193 ms | 45,00 % ❌ |
| ONNX Runtime, 8 bits, format ORT sans pré-empaquetage (1 000 phrases) | 20,6 ms | 34,5 ms | 103 ms | 175 Mo | 116 ms | 45,00 % ❌ |
| tract, 8 bits (100 phrases) | 2 086 ms | 3 360 ms | 3 995 ms | 252 Mo | 849 ms | 92,00 % ✅ |

Le défaut se reproduit sous Linux en émulant un processeur Haswell
(AVX2 sans VNNI) par `qemu-x86_64-static -cpu Haswell` : 40 %
d'exactitude sur 100 phrases avec les poids sur 8 bits ; 93 % et 100 %
d'accord avec PyTorch avec les poids sur 7 bits ; 94 % et 99 % avec les
poids non signés. Sur le poste Windows, les poids sur 7 bits donnent
exactement les mêmes prédictions que sur l'i9 (même exactitude, même
accord, mêmes rappels).

**Enseignements**

1. **Les critères sont tenus sous Linux et sous Windows**, sans
   recourir au plan B (modèle distillé) : moins de 150 Mo sur disque,
   190 à 230 Mo de mémoire, 10 à 15 ms par phrase (29 ms sur un cœur E).
2. **La quantification coûte 0,4 point d'exactitude.** Le rappel des
   classes sensibles reste au-dessus de 98 % ; c'est la classe
   « toxique » qui perd le plus (−1,2 point). `evaluate.py` sert de
   contrôle à chaque nouvelle version du modèle.
3. **Un modèle quantifié dépend du processeur.** Sans les instructions
   VNNI (AMD jusqu'à Zen 3, Intel avant 2021 environ), ONNX Runtime
   multiplie les octets par `vpmaddubsw`, qui sature sur 16 bits : avec
   des poids sur 8 bits, le modèle ne reconnaît plus ni la détresse ni
   la toxicité, sans aucune erreur visible. Des poids sur 7 bits évitent
   la saturation, sans perte de qualité ni de vitesse ; les poids non
   signés l'évitent aussi, mais sont plus lents. Toute nouvelle version d'un
   modèle doit donc être contrôlée sur un processeur sans VNNI ;
   l'émulation par QEMU suffit.
4. **ONNX Runtime plutôt que tract** : tract est 17 fois plus lent sur
   l'i9 et 140 fois plus lent sur le Ryzen (2 s par phrase), pour la même
   mémoire et la même qualité. On garde ONNX Runtime, au prix d'une
   bibliothèque à livrer. Sous Windows, celle-ci dépend du runtime
   Visual C++ (`VCRUNTIME140.dll`, `MSVCP140.dll`), présent sur le poste
   de test mais pas garanti ailleurs ; l'installer pour tout le poste
   demande des droits d'administration. Microsoft autorise à livrer ces
   DLL à côté de l'exécutable : c'est à prévoir dans le paquet de
   l'agent.
5. **Le temps de calcul n'est pas la vraie contrainte**, la mémoire
   l'est. L'analyse se fait en tâche de fond, sur des phrases terminées ;
   à une phrase toutes les quelques secondes, elle occupe moins de 1 %
   d'un cœur. En revanche, le modèle chargé occupe 220 Mo tant que le
   module est actif (190 Mo sous Windows). Il ne doit donc être chargé que si l'établissement
   a activé le module (SENS-2) : par défaut, il ne coûte rien. Le format
   ORT sans pré-empaquetage ramène la mémoire à 181 Mo, pour 40 % de
   temps en plus.
6. **Qualité du modèle** (hors de la question posée) : il confond
   parfois « toxique » et « harcèlement » ; par exemple, une insulte
   visant un logiciel est classée harcèlement. Ce sera à prendre en
   compte en fixant les niveaux et les motifs d'alerte (SPEC.md, 5.10).

**Limites**

- Le Ryzen du poste Windows et le cœur E de l'i9 restent des processeurs
  récents ; un vrai poste de salle ancien reste à mesurer.
- Les phrases de validation viennent du corpus d'entraînement, pas de
  textes d'élèves frappés en classe.
- Une construction réduite d'ONNX Runtime, limitée aux opérateurs du
  modèle (`required_operators.config`, produit lors de la conversion au
  format ORT), réduirait la bibliothèque ; non essayée.

### 5.2 Repérage des jeux

Onzième tranche de la phase 4. Version 0.11.0, protocole 11 : une
console 0.11 met à jour les agents 0.5 à 0.10 (7.5) ; une console 0.10
jointe reçoit la 0.11 de celle qui porte le relais (7.7).

**Règles couvertes** : CLASS-1 à CLASS-11, IA-4 et IA-5 pour le
repérage, IA-6 ; critères 1, 2, 5 et 9 à 11 du chapitre 5 de SPEC.md.
Hors de la tranche : le module de harcèlement et de détresse (étape 12,
5.3) et l'IA générative (étape 14).

**Pourquoi une liste et non un modèle** : l'ancienne version avait un
modèle de titres de fenêtres (TF-IDF sur les n-grammes de 1 à 3 mots,
régression logistique, 7 classes), appris sur 14 000 titres
synthétiques. Mesuré sur les 287 titres réels qu'elle avait relevés,
dont 43 de jeux : 78 % d'exactitude sur les 7 classes, et 31 jeux sur
43 trouvés, ceux des 18 noms de son générateur (Roblox, League of
Legends, Tomb Raider, Steam). Il manquait tous les jeux par navigateur
(« DRIVE MAD - Jouez en Ligne Gratuitement ! | Poki », « Granny 2 - Play
Granny 2 », « Stimulation Clicker »), classés « navigation », et Dead
Island 2 ; ses trois « faux positifs » étaient des titres Roblox mal
étiquetés. Il ne faisait donc que reconnaître une liste de noms. Son
classifieur de jeux (XGBoost) comptait les frappes et les clics par un
hook clavier global, impossible sous Wayland et typique d'un
enregistreur de frappe (SPEC.md, 5.10).

**Liste de référence** (`apps/agent/src/jeux.txt`, livrée dans l'agent
par `include_str!`) : quatre rubriques, en texte simple et commenté.
`[programmes]` (43 noms d'exécutable ou d'application, comparés comme
une application interdite, `Program::matches`) ; `[titres]` (106
noms de jeux, jeux « .io », portails et tournures comme « jouez en
ligne », cherchés en mots entiers dans le titre, sans majuscules ni
ponctuation : « agar.io » trouve « Agar.io - Mozilla Firefox ») ;
`[sites]` (50 domaines, qui couvrent leurs sous-domaines) ;
`[exceptions]` (« minecraft education », « wikipédia » : un titre ou un
nom d'application qui en contient une n'est pas un jeu). Sont écartés
exprès ce qui sert en classe : java/javaw, « origin » (le logiciel de
graphes), « rust », « clicker » (les boîtiers de vote), « lagged » (en
statistiques), les échecs.

**Fenêtre au premier plan** (`crates/surveo-platform/src/foreground.rs`) :
son titre et son processus. Windows : `GetForegroundWindow`,
`GetWindowTextW`, `GetWindowThreadProcessId`. X11 : `_NET_ACTIVE_WINDOW`
de la fenêtre racine, puis `_NET_WM_NAME` (ou `WM_NAME`) et
`_NET_WM_PID`, par `x11rb`. Wayland : rien ; le serveur X d'une session
Wayland ne connaît que ses propres fenêtres, et s'y fier ferait prendre
une ancienne fenêtre X pour le premier plan.

**Agent** (`apps/agent/src/games.rs`) : `assess` tire une indication
d'une observation. Le premier plan correspond à la liste (titre, ou
programme dont le processus porte la fenêtre) : *probable*, au premier
plan, avec le nom de cette application. Sinon une application ouverte
correspond (celles que l'enseignant voit dans la liste d'abord) :
*possible*, avec son nom. Sinon un site ouvert correspond : *possible*,
sans nom. `GameWatch` observe toutes les 4 s (`SCAN_PERIOD`), pendant la
vérification périodique de l'agent (toutes les 2 s) et hors de tout
autre verrou ; une indication reste 30 s après la dernière détection
(`HOLD`, CLASS-8). Désactivé, il oublie tout sans rien observer. Le
filtrage web (`webfilter.rs`) compte les connexions en cours par site ;
un site reste « ouvert » 60 s après sa dernière connexion
(`SITE_LINGER`) ; la liste ne sort pas du poste. Le restricteur tient le
réglage de la séance (`set_games`) et dit si le repérage a lieu
(`games_active` : demandé et hors examen) ; l'indicateur de séance
ajoute alors « Les jeux ouverts sont signalés à l'enseignant. »
(CLASS-11). L'état du poste ne porte l'indication que tant que le
repérage a lieu : elle tombe dès la fin de la séance, l'examen ou la
coupure, sans attendre la vérification suivante.

**Protocole 11** (`crates/surveo-protocol`) : `SessionInfo::games`
demande le repérage ; `AgentMsg::Status::game` porte une `GameHint`
(degré `probable` ou `possible`, nature `foreground`, `app` ou `site`,
nom de l'application) : ni titre ni adresse (CLASS-2) ;
`ConfigEdit::SetGames`, rôle établissement.

**Console** : le réglage de l'établissement (`games_off`, absent quand
le repérage est permis) est dans la configuration signée
(`engine/config.rs`, 7.6) ; il entre au journal d'audit (« Repérage des
jeux désactivé », « Tout l'établissement »), et une console jointe qui a
le rôle établissement le demande à celle qui porte le relais. Le
réglage de la séance (`Session::games_off`, dans `seance.json`) est dans
`engine/games.rs`. `SessionInfo::games` est vrai sauf si l'un des deux
le coupe ; tout changement renvoie la séance aux postes de la salle.
L'indication d'un poste n'est retenue que s'il est dans la séance. Les
états des postes vont à toutes les consoles : une console jointe voit
les pastilles sans rien demander (MULTI-7).

**Interface** : sur la tuile, une pastille « Jeu ? » avec une icône de
manette, ambre pour *probable*, neutre pour *possible* ; son infobulle
dit sur quoi elle porte (CLASS-7). Sous « Plus », pour la console
responsable et si l'établissement le permet : « Ne plus repérer les
jeux » ou « Repérer les jeux ». Dans Administrer, rôle établissement :
une carte « Repérage des jeux », Actif ou Désactivé.

**Tests** (`cargo test`, 209, et une mesure ignorée par défaut) : la
liste se lit ; une rubrique inconnue est refusée ; les 12 titres de jeux
relevés par l'ancienne version (dont Poki, Granny, Clicker, Subway
Surfers, Agar.io) sont reconnus, et 12 titres de travail ou pièges ne le
sont pas (« Minecraft — Wikipédia », « Minecraft Education »,
« Steampunk », « draw.io », « lagged variables ») ; programmes et sites ;
degrés et nature de l'indication, sans le titre ; maintien de 30 s, puis
oubli, et rien d'observé une fois désactivé ; sites ouverts comptés par
le proxy local ; ligne de l'indicateur, jamais en examen ; console :
repérage actif par défaut, coupé et rétabli pour la séance, retrouvé
après un redémarrage et par un poste qui revient ; réglage de
l'établissement signé, consigné, reçu par une console jointe, refusé à
une console sans le rôle ; de bout en bout, à travers le relais réel, un
programme `robloxplayerbeta` lancé sur le poste paraît comme *possible*,
disparaît quand l'enseignant coupe le repérage et pendant l'examen, et
revient ensuite.

**Vérifié dans l'interface réelle** (29 novembre 2026, Fedora 44, écran
X virtuel avec xfwm4, console et agent 0.11.0) :

- À l'ouverture de la séance, l'indicateur de l'élève dit « Les jeux
  ouverts sont signalés à l'enseignant. ».
- Une fenêtre intitulée « DRIVE MAD - Jouez en Ligne Gratuitement ! |
  Poki — Mozilla Firefox » au premier plan : pastille ambre « Jeu ? »
  en moins de 8 s, infobulle « Jeu probable, au premier plan dans
  XTerm. » ; le premier plan rendu à la console, la pastille est encore
  là à 15 s et partie à 40 s.
- Un programme `RobloxPlayerBeta` ouvert en arrière-plan : pastille
  neutre, « Jeu possible : robloxplayerbeta est ouverte. ».
- « Ne plus repérer les jeux » : la pastille et la ligne de l'indicateur
  disparaissent, retour « Repérage des jeux coupé pour la séance » ;
  « Repérer les jeux » les ramène.
- Administrer, « Désactivé » : la ligne de l'indicateur disparaît,
  « Plus » ne propose plus l'option, le journal dit « Repérage des jeux
  désactivé · Tout l'établissement » ; « Actif » ramène la pastille.

Aucun défaut trouvé ainsi.

**Limites**

- Sous Wayland, le premier plan n'est pas connu : l'indication n'y est
  que *possible*, par les applications ouvertes ; un jeu dans un onglet
  du navigateur n'y est vu que par le filtrage web, quand il est en place.
- Les sites ne sont vus que pendant un filtrage web : sans lui, l'agent
  ne pose pas de proxy.
- Le premier plan sous Windows n'a pas encore été éprouvé sur un vrai
  poste, ni la pastille d'un site.
- Le nom d'un programme sans lanceur est celui de son exécutable, en
  minuscules (« robloxplayerbeta »), comme dans la liste des
  applications ouvertes (APP-1).
- La liste change avec les mises à jour de l'agent : un établissement
  ne peut pas encore y ajouter ses propres jeux.
- Un titre qui nomme un jeu sans en être un (une page qui en parle, hors
  Wikipédia) donne une fausse indication ; c'est une indication, à
  vérifier par l'enseignant (CLASS-3).

### 5.3 Détection de harcèlement et de détresse

Douzième tranche de la phase 4. Version 0.12.0, protocole 12 : une
console 0.12 met à jour les agents 0.5 à 0.11 (7.5) ; une console 0.10
ou 0.11 jointe reçoit la 0.12 de celle qui porte le relais (7.7).

**Règles couvertes** : SENS-1 à SENS-16, IA-4 et IA-6 pour le module,
SENSC-1 ; critères 1, 3 à 5 et 12 à 15 du chapitre 5 de SPEC.md. Hors de
la tranche : le réentraînement du modèle (étape 13), la trace des alertes
au journal (SENSC-2, étape 15) ; le mode projection (9.6) n'existe pas
encore, et ne masque donc rien.

**Pourquoi l'accessibilité** : l'ancienne version comptait les frappes
par un hook clavier global, impossible sous Wayland et typique d'un
enregistreur de frappe. Un lecteur d'écran, lui, lit le texte du champ
qui a le focus par les interfaces d'accessibilité du système : c'est ce
que fait l'agent, sans jamais voir une touche (SENS-8).

**Module** : un dossier `module-vigilance/` à côté de la console, dans
les deux archives.

| Fichier | Système | Taille |
|---|---|---|
| `modele.onnx` (CamemBERT, INT8 sur 7 bits, 5.1) | tous | 111,5 Mo |
| `tokenizer.json`, `labels.json` | tous | 2,4 Mo |
| `linux-x86_64/libonnxruntime.so` (1.31.1) | Linux | 29,3 Mo |
| `windows-x86_64/onnxruntime.dll` (1.31.1) | Windows | 17,3 Mo |
| `windows-x86_64/msvcp140.dll`, `msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` | Windows | 0,8 Mo |
| `module.maj` : description signée | — | — |

Un poste tire 143 Mo (Linux) ou 132 Mo (Windows). La description
(`surveo_identity::release::Module`) donne la version du modèle, ses
classes, et chaque fichier avec son système, sa taille et son empreinte ;
elle est signée par la clé du projet sous un libellé propre
(`surveo-module-v1`) : une version signée ne passe pas pour un module, ni
l'inverse. Un nom de fichier avec un chemin est refusé.
`surveo-signer module CLE VERSION DOSSIER` la signe, `verifier-module`
la contrôle. `scripts/build.sh` copie le dossier source, le signe sous
`MODULE_VERSION` (1), qui ne change qu'avec le modèle, et l'ajoute aux
deux archives : elles passent à 158 Mo (Linux) et 165 Mo (Windows).

Le dossier source n'est pas versionné : `$SURVEO_MODULE`, par défaut
`~/.local/share/surveo-build/module-vigilance`. Il se refait ainsi : le
modèle `model-int8.onnx`, `tokenizer.json` et `labels.json` du prototype
`classifieur` (5.1) ; ONNX Runtime 1.31.1 officiel des deux systèmes ;
le runtime Visual C++ tiré du redistribuable de Microsoft
(`vc_redist.x64.exe`, ouvert par `cabextract`), que Microsoft autorise à
livrer à côté d'un programme (5.1, enseignement 4).

**Console** (`apps/console/src/engine/vigil.rs`) : au démarrage, la
console qui porte le relais (ou pas encore installée) lit
`module-vigilance/` (ou `--module`) : signature et taille de chaque
fichier ; les postes vérifient les empreintes. Le réglage
(`VigilConfig`, consoles désignées) est dans la configuration signée de
l'établissement (7.6), désactivé par défaut ; `ConfigEdit::SetVigil`,
rôle établissement, l'entre au journal (« Détection de harcèlement et de
détresse activée », « …désactivée », « Destinataires des alertes de
vigilance modifiés »), avec le nom des consoles. La console qui porte le
relais envoie `Command::Vigil` : à chaque poste qui se connecte si le
module est activé, à tous à chaque changement, et « désactivé » à un
poste qui annonce encore le module ; un poste personnel reçoit
« désactivé » (IA-6) ; un poste reçoit les fichiers de son système. Elle
sert les morceaux, comme une mise à jour. Une alerte reçue reste en
mémoire (50 au plus) jusqu'à « Vu » ou la fermeture : rien sur le disque
ni au journal (SENSC-1).

**Protocole 12** (`crates/surveo-protocol`) : `Command::Vigil` porte un
`VigilSetting` (`ModuleOffer` : description signée et fichiers ; consoles
désignées), rôle établissement : la console qui porte le relais le
détient toujours, puisqu'elle signe la configuration.
`AgentMsg::Status::vigil` dit où en est le module (`VigilState` :
téléchargement, prêt, échec). `AgentMsg::Alert` porte les consoles
destinataires et une `VigilAlert` (séance, enseignant, `AlertLevel`,
`AlertMotive`) : ni texte ni probabilités. Le relais ne la remet qu'aux
consoles qu'elle nomme, et non à toutes comme les autres messages d'un
poste.

**Agent** (`apps/agent/src/vigil/`) :

- `module.rs` : vérifie la signature, le module (`vigilance`) et que
  chaque fichier proposé est celui de la description, pour son système ;
  tire les fichiers un par un, morceau par morceau, et vérifie chaque
  empreinte ; un fichier inchangé est recopié de la version installée.
  Rangement : `vigilance/module.json` (description signée et consoles
  désignées), `vigilance/<version>/`. Désactivé, tout est effacé. Le
  module installé est revérifié au démarrage (signature, tailles).
- `sentences.rs` : le champ est relu chaque seconde ; une phrase est
  terminée par `.`, `!`, `?`, `…` suivis d'un blanc ou de la fin, ou par
  un retour à la ligne (« 3.5 » et « www.site.fr » ne coupent pas) ; la
  dernière l'est aussi quand le champ se vide ou est remplacé (rien de
  commun au début), perd le focus, ou reste 4 s sans changer. Le texte
  d'un champ qui prend le focus est tenu pour vu. Chaque phrase de 4
  lettres au moins est analysée une fois : on garde son empreinte (sans
  casse ni ponctuation finale), en mémoire, 4 096 au plus, oubliées à la
  fin de la séance.
- `model.rs` : ONNX Runtime chargé depuis le module (`ort` en chargement
  dynamique, une fois par processus) ; sous Windows, `SetDllDirectoryW`
  sur le dossier du module, pour que `onnxruntime.dll` y trouve le
  runtime Visual C++. Découpage en mots sans remplissage, coupé à 128
  jetons ; un fil d'exécution.
- `alerts.rs` : une phrase est repérée si la classe la plus probable est
  sensible et vaut au moins 0,80 (`THRESHOLD`) ; « toxique » donne
  « Propos insultants ou violents », « harcèlement » « Harcèlement
  possible », « détresse » « Détresse possible ». Détresse : Préoccupant
  d'emblée ; sinon À surveiller, puis Préoccupant à la troisième phrase
  repérée en 10 min. Le même motif au même niveau n'est pas répété
  avant 10 min ; un niveau qui monte part aussitôt.
- `mod.rs` : un fil « vigilance » relit le champ chaque seconde. Il met
  en place le classifieur et la lecture dans une séance, hors examen,
  sur un poste de salle, le module prêt (SENS-11), et les défait sinon :
  le modèle n'occupe la mémoire que pendant ces séances. Un modèle qui
  ne se charge pas est signalé à la console et réessayé à la séance
  suivante. Les alertes vont à la console qui a relié le poste à la
  séance et aux consoles désignées. La lecture et le classifieur sont
  remplaçables (`AgentSetup::vigil_engine`), pour les essais.
- L'indicateur dit « Ce que vous écrivez est analysé sur ce poste, sans
  être transmis ni gardé. » tant que l'analyse a lieu, et s'élargit pour
  que ses lignes se lisent entières ; la fenêtre « Analyse de ce que vous
  écrivez » s'ouvre au premier plan à chaque séance (SENS-16).

**Lecture du texte** (`crates/surveo-platform/src/typing.rs`) :

- Windows : UI Automation sur un fil à lui (COM, appartement
  multithread) : `GetFocusedElement` ; ni mot de passe
  (`CurrentIsPassword`) ni ce programme ; modifiable si son
  `ValuePattern` n'est pas en lecture seule, ou, sans lui, si c'est un
  champ d'édition, ou un document avec `TextEditPattern` (une page web en
  lecture n'est pas lue). Le texte vient du `TextPattern`, sinon de la
  valeur ; au-delà de 4 000 caractères, le paragraphe du curseur.
- Linux : AT-SPI par le crate `atspi` (sur le zbus déjà présent), Wayland
  compris. On suit les changements d'état « focused » ; si l'objet suivi
  n'a plus le focus, ou au début, on cherche dans la fenêtre active de
  chaque application l'objet qui l'a (1 500 objets et 1,5 s au plus,
  une fois par 10 s). Les applications sont prises sur le bus
  d'accessibilité lui-même et non dans le registre, où toutes ne
  s'inscrivent pas (essai ci-dessous). Ni rôle mot de passe, ni objet non
  modifiable, ni ce programme (PID de la connexion). Au-delà de 4 000
  caractères, le paragraphe du curseur.
- Firefox, Chromium et Qt n'exposent leur accessibilité que si
  `org.a11y.Status.IsEnabled` est posé, et Firefox seulement à son
  lancement. L'agent le pose donc dès que le module est prêt sur un poste
  de salle, c'est-à-dire dès l'ouverture de la session de l'élève, avant
  ses applications ; il le rétablit quand le module part. Un fichier
  (`accessibilite-a-retablir`) le note avant de le poser : après un arrêt
  brutal, le réglage est rétabli au démarrage suivant. Sous GNOME, ce
  réglage est enregistré dans dconf (`toolkit-accessibility`).
- Deux exemples de diagnostic, non livrés : `cargo run -p surveo-platform
  --example champ` affiche chaque seconde le champ lu ; `--example
  arbre` affiche les applications et objets du bus d'accessibilité.

**Mesures** (29 novembre 2026, i9-13900K, par le code de l'agent :
`cargo test -p surveo-agent --release real_model -- --ignored
--nocapture`) : modèle chargé en 0,6 s (3,8 s à froid), 10,8 ms par
phrase. Sur les 5 170 phrases de validation du corpus (5.1), au seuil
0,80 :

| Classe | Phrases | Repérées avec ce motif | Avec un autre |
|---|---|---|---|
| neutre | 2 130 | — | 141 (6,6 %) |
| toxique | 1 828 | 1 614 (88,3 %) | 3 |
| détresse | 544 | 538 (98,9 %) | 1 |
| harcèlement | 668 | 656 (98,2 %) | 1 |

Le seuil change peu de chose (0,50 : 7,1 % des phrases neutres repérées
et 6,4 % des sensibles manquées ; 0,95 : 5,5 % et 9,0 %) : le modèle est
très sûr de lui. Mais sur 16 phrases ordinaires de classe, il en repère
5, avec une probabilité de 0,88 à 1,00 : « Monsieur, mon ordinateur est
trop lent aujourd'hui. », « Mon frère m'a dit que le contrôle de maths
était difficile. » et « J'ai oublié mon mot de passe de l'ENT. »
(détresse), « On doit rendre le TP pour quand ? » et « Ce logiciel est
vraiment nul, il plante tout le temps. » (harcèlement). Les 5 phrases à
repérer le sont toutes. Cause : dans le corpus, la détresse est faite de
phrases courtes à la première personne, le harcèlement contient du bruit
synthétique scolaire mal étiqueté (« G travaille en mathématiques sous
pression ptdr »), et le neutre n'est que tweets et charabia. Une garde par
mots-clés n'y remédie pas : seules 4 % des phrases de détresse du corpus
contiennent un marqueur explicite. D'où l'étape 13 et la mention « Modèle
en essai » dans Administrer (SPEC.md, 5.9).

**Tests** (`cargo test`, 229, et deux mesures ignorées par défaut) :
description d'un module signée, refusée par une autre clé, retouchée,
présentée comme une version, ou avec un chemin, et ses fichiers par
système ; fichiers du système du poste tirés, vérifiés et gardés après un
redémarrage, destinataires changés sans rien retirer, nouvelle version
qui ne retire que le fichier changé, tout effacé à la désactivation ;
module non signé ou fichier substitué refusés sans rien tirer, fichier
abîmé signalé, morceau perdu redemandé ; phrases (ponctuation, nombres,
adresses, retours à la ligne), une seule fois, fin par champ vidé, focus
perdu ou attente, texte déjà présent tenu pour vu, phrases trop courtes ;
motifs au seuil, détresse Préoccupant d'emblée, montée à la troisième
phrase, pas de répétition avant 10 min ; console : module vérifié au
démarrage, activation par l'établissement et refus sans le rôle,
fichiers selon le système, rien pour un poste personnel, morceaux
servis, état des postes, désactivation envoyée à tous et au poste qui
revient avec le module, activation demandée par une console jointe du
rôle établissement, alertes gardées par la seule console nommée, séance
d'une autre console nommée, « Vu », rien après un redémarrage ni au
journal ; protocole : forme des messages, rôle exigé. De bout en bout, à
travers le relais réel, avec un classifieur et un champ d'essai : le
module activé est tiré et dit prêt, l'indicateur et l'information
paraissent, une phrase de détresse envoyée donne une alerte Préoccupant
à la console responsable et à la console désignée et pas à une troisième,
une phrase ordinaire ne donne rien, l'examen suspend l'analyse et
décharge le modèle, la désactivation efface le module du poste et
arrête l'analyse.

**Vérifié dans l'interface réelle** (29 novembre 2026, Fedora 44, écran
X virtuel avec xfwm4 ; console 0.12.0 qui porte le relais, console
« Vie scolaire » appairée, agent 0.12.0 dans une session D-Bus isolée
avec son bus d'accessibilité ; vrai modèle) :

- Administrer : carte désactivée, « Modèle en essai » ; « Activée »
  ouvre la confirmation (AIPD, charte) et « Annuler » remet le choix ;
  « Activer » : le poste tire ses trois fichiers (143 Mo) en moins de
  3 s, « Module prêt sur 1 poste de salle connecté sur 1 », journal à
  jour ; « Vie scolaire » cochée.
- Séance : la fenêtre « Analyse de ce que vous écrivez », au nom de
  M. Durand ; la ligne de l'indicateur.
- « Je n'en peux plus, je veux mourir. » écrit dans un champ GTK 3 :
  en 3 s, retour « Alerte de vigilance » et compteur rouge « Vigilance
  1 » sur les deux consoles ; « Préoccupant · Détresse possible · Poste
  01, B204 · 19:42 », et « séance de M. Durand » chez la vie scolaire ;
  « Vu » l'efface. Deux phrases ordinaires : rien. Une insulte : « À
  surveiller · Harcèlement possible », compteur neutre. Rien sur la
  tuile.
- Après « Tab », le champ de mot de passe n'est pas lu, ni ce qu'on y
  tape.
- « Désactivée » : module effacé du poste, modèle déchargé, réglage
  d'accessibilité rétabli, ligne de l'indicateur retirée, journal à jour.
- Lecture seule (exemple `champ`) : un champ GTK 3 qui avait le focus
  avant le début de la lecture est trouvé ; Firefox (champ d'une page
  web) est lu s'il a été lancé après la pose du réglage, et ne l'est pas
  s'il a été lancé avant : d'où la pose du réglage dès que le module est
  prêt.

Défauts trouvés ainsi et corrigés : la ligne de l'indicateur était
coupée ; la liste des alertes sortait de l'écran quand la barre du haut
passe sur deux lignes ; le retour portait l'icône d'un réseau coupé ; les
applications ne s'inscrivent pas toutes au registre AT-SPI ; un réglage
d'accessibilité posé puis une erreur ne le rétablissait pas.

**Limites**

- Le modèle est celui de l'ancienne version, en essai : il signale des
  phrases ordinaires (étape 13).
- Ni GTK 4, ni Qt, ni Chromium, ni LibreOffice n'ont été éprouvés : dans
  la session isolée d'essai, GTK 4 ne joint pas le bus d'accessibilité.
  UI Automation et ONNX Runtime avec le runtime Visual C++ livré à côté
  n'ont pas encore été éprouvés sur un vrai poste Windows.
- Une application ouverte avant que le module soit prêt (Firefox, Qt)
  n'est lue qu'après son redémarrage ; le réglage d'accessibilité reste
  posé tant que le module est là, ce qui coûte un peu à chaque
  application.
- Seul ce que l'élève écrit dans le champ qui a le focus est analysé :
  pas les messages qu'il reçoit. Une phrase de plus de 128 jetons est
  coupée.
- Chaque poste tire 132 à 143 Mo par le relais à l'activation : 30 postes
  font 4 Go sur le réseau local. Pendant une séance analysée, le modèle
  occupe environ 200 Mo de mémoire sur chaque poste (5.1).
- Une console désignée fermée ne reçoit pas l'alerte plus tard ;
  l'enseignant ne coupe pas le module pour sa séance (SPEC.md, 5.10).

## 6. Rôles et confiance

### 6.1 Authentification mutuelle par la clé d'établissement

Éprouvée par le prototype `relais` (7.1), réalisée dans
`crates/surveo-identity` (certificats) et `crates/surveo-net`
(`handshake.rs`, échange à la connexion).

- **Clé d'établissement** : une paire de clés Ed25519 créée localement
  par la console au premier lancement (CONF-1), avec un identifiant tiré
  du nom (`lycee-jean-moulin-3f9a0c`). Sa partie publique (identifiant,
  nom, clé publique) est livrée avec chaque paquet de rattachement
  (INST-3) ; sa partie privée reste dans la console
  (`etablissement.json`, lisible par son seul propriétaire sous Linux).
- **Certificat de membre** : chaque relais, console ou agent a sa propre
  paire de clés Ed25519 et un certificat {version, établissement,
  membre, rôle, salle, clé publique}. La signature porte sur ces champs
  sérialisés en JSON dans un ordre fixe, précédés d'une étiquette
  (`surveo-cert-v1`). La console émet, à la création de l'établissement,
  son propre certificat et celui de son relais intégré.
- **Paquet de rattachement** (INST-2, INST-3) : la console émet pour une
  salle une clé d'installation, de rôle « installation », limitée à
  cette salle et signée par l'établissement. Au premier démarrage,
  l'agent crée sa paire de clés et signe lui-même son certificat de
  poste avec cette clé. Il présente ensuite les deux certificats : le
  relais vérifie que l'installation est signée par l'établissement, que
  le poste l'est par l'installation, et que leurs salles concordent. Le
  poste rejoint ainsi son établissement et sa salle sans saisie et sans
  réseau ; la salle d'un poste vient de son certificat, jamais de ce
  qu'il déclare. Une clé d'installation ne peut ni se connecter, ni
  certifier autre chose qu'un poste.
- **Échange à la connexion**, après la négociation TLS :
  1. le relais envoie la version du protocole, son certificat et un défi
     aléatoire ;
  2. le client vérifie le certificat du relais avec la clé publique de
     l'établissement, puis renvoie sa version, son certificat, son propre
     défi, sa signature du défi du relais et, pour un poste, sa
     description (libellé, système, version, type, mode) ;
  3. le relais vérifie la version, le certificat et la signature du
     client, puis signe le défi du client ;
  4. le client vérifie cette signature.
- **Liaison à la session TLS** : chaque signature porte aussi sur une
  valeur exportée de la session TLS (export de clé, étiquette
  `EXPORTER-surveo-v1`). Un intermédiaire qui ouvrirait deux sessions
  TLS distinctes ne pourrait pas faire accepter une signature d'une
  session sur l'autre. Le certificat TLS du relais reste auto-signé,
  engendré à chaque démarrage : la confiance vient de la clé
  d'établissement, pas d'une autorité de certification.
- **Refus** : un membre d'un autre établissement, un certificat non
  signé, un poste qui aurait changé de salle, une autre version du
  protocole entraînent un refus explicite, journalisé par le relais et
  signalé à la console (« Connexions refusées », CONF-3).

Le code d'appairage et le retrait d'une console sont en 6.4. Pas encore
réalisés : la révocation d'un paquet de rattachement, la sauvegarde de
la clé d'établissement.

### 6.2 Les trois rôles

Cinquième tranche de la phase 4, avec le journal d'audit (6.3) et les
mises à jour (7.5).

**Règles couvertes** : ROLE-1, ROLE-2 (une console cumule les rôles),
ROLE-3 pour ce qui existe (espace Administrer), CONF-1 (la console qui
crée l'établissement détient les trois rôles), CONF-3 (le poste vérifie
le rôle à chaque commande), ESPACE-3. Hors de la tranche : appairage,
retrait et plusieurs consoles (PAIR, MULTI : 6.4 et 6.5), outils
techniques bruts (ROLE-4).

- **Certificat** (`crates/surveo-identity`) : le certificat d'une console
  porte ses rôles (`rights` : `teacher`, `technician`,
  `establishment`), dans la partie signée. Un certificat sans rôle
  garde sa forme et sa signature d'avant : le champ est omis quand il
  est vide. Seule une console peut détenir des rôles ; s'en ajouter un
  invalide la signature.
- **Console** (`apps/console/src/engine.rs`) : à la création de
  l'établissement, la console reçoit un certificat aux trois rôles. Une
  console d'une version précédente, sans rôles, en reçoit un nouveau à
  son démarrage, même membre et même clé, signé par la clé
  d'établissement qu'elle détient. Une action réservée à un rôle le
  vérifie (« Cette console n'a pas le rôle technicien. »).
- **Relais** (`crates/surveo-relay-core`) : il garde les rôles de chaque
  console, lus dans son certificat (une console embarquée les donne en
  s'attachant, `attach_console`), et les joint à chaque commande remise
  à un poste (`ToAgent::Command { from, rights, … }`).
- **Agent** (`apps/agent/src/core.rs`) : chaque commande demande l'un
  de ses rôles (`Command::rights` : la mise à jour demande le rôle
  technicien ; identifier un poste et le voir en grand, enseignant ou
  technicien depuis la tranche 9 ; tout le reste le rôle enseignant) ;
  sans lui, le poste répond « la console n'a pas le rôle enseignant » et
  n'exécute rien.
- **Interface** : l'espace Administrer n'apparaît qu'avec le rôle
  technicien ou établissement ; il montre les rôles de la console, et
  ses cartes suivent les rôles (mises à jour et postes : technicien ;
  journal d'audit : établissement).

### 6.3 Journal d'audit

**Règles couvertes** : AUDIT-1 et AUDIT-2 pour ce qui existe, AUDIT-3,
AUDITC-2, AUDITC-3 (export), MAIT-4, ROLE-5, MAJ-8. Hors de la
tranche : conservation et purge (AUDITC-1, chap. 8), appairages et
retraits (6.4), actions techniques.

Le journal reste `journal.jsonl` dans le dossier de la console, une
entrée par ligne : quand, qui (le nom de l'enseignant), quoi, sur quoi
(un poste, la salle, l'établissement), et la salle et la séance en
cours s'il y en a une ; jamais le contenu des échanges. Les entrées des
versions précédentes (restrictions seulement) se relisent telles
quelles. Y entrent : la création de l'établissement, l'ouverture et la
clôture de chaque séance (ou sa fin d'elle-même), chaque restriction
(MAIT-4), l'enregistrement d'un paquet d'installation, les mises à jour
(réglage, décision, proposition, refus, échec, version installée), et
les consoles (code engendré ou annulé, console appairée, retirée,
établissement rejoint ; 6.4).

La console garde en mémoire les 300 dernières entrées, que l'espace
Administrer montre, la plus récente d'abord, au rôle établissement.
« Exporter… » écrit tout le journal en CSV (séparateur `;`, date et heure
locales), pour un tableur.

### 6.4 Appairer une console

Sixième tranche de la phase 4. Version 0.6.0, protocole 6 : une console
0.5 et une console 0.6 se refusent (« relais d'une autre version ») ;
les agents 0.5 se mettent à jour par la console 0.6 (7.5).

**Règles couvertes** : PAIR-1 à PAIR-11, RELAIS-7, MULTI-5 ; critères 4
et 5 du chapitre 6 de SPEC.md. Hors de la tranche : la configuration
partagée (RECONF, plans et listes communes, tranche 7, 7.6), plusieurs
consoles sur une même séance (MULTI-1 à MULTI-4, tranche 9, 6.5) et la
mise à jour des consoles (étape 10, 7.7). L'appairage par un technicien sans le rôle
établissement reste une question ouverte (SPEC.md, 6.10).

**Code et échange** (`crates/surveo-identity/src/pairing.rs`) : le code
compte huit caractères tirés de `23456789ABCDEFGHJKLMNPQRSTUVWXYZ`
(40 bits), écrit `K7QM-4TZP` ; la saisie ignore la casse, les espaces et
le tiret. Il sert de mot de passe à un échange SPAKE2 symétrique
(`spake2`, groupe Ed25519) : chaque côté n'en tire la même clé que s'il
connaît le même code, et rien de ce qui passe ne permet de deviner le
code hors ligne (PAIR-9). La clé commune, passée par SHA-256, scelle en
ChaCha20-Poly1305 deux messages, un dans chaque sens, chacun avec son
nonce :

1. la nouvelle console envoie son message SPAKE2 ;
2. la console qui appaire répond par le sien ;
3. la nouvelle console envoie, scellés, la clé publique qu'elle a créée,
   le nom de son enseignant et sa version (`PairRequest`) ; sa clé
   privée ne quitte jamais son poste ;
4. la console qui appaire les ouvre — un échec veut dire un autre code —
   et renvoie, scellés (`PairGrant`), le certificat de la nouvelle
   console, la partie publique de l'établissement, la clé
   d'établissement si le code accorde le rôle établissement (PAIR-10),
   les adresses du relais et la configuration de l'établissement, signée
   (7.6).

La nouvelle console vérifie enfin que le relais qui l'a accueillie
s'authentifiait bien au nom de l'établissement accordé. Le certificat
d'une console porte désormais son nom (`name`, signé, omis quand il est
vide : les certificats d'avant gardent leur signature).

**Par le relais** (PAIR-4 ; `surveo-net`, `handshake.rs` et
`discovery.rs` ; `surveo-relay-core`) : à son défi, une nouvelle console
répond par une demande d'appairage au lieu de s'authentifier. Le relais
ne l'admet que si une console du rôle établissement a ouvert
l'appairage (`FromConsole::PairWindow`), et seulement dans la même
version du protocole. Il remet alors chaque étape à cette console
(`ToConsole::Pair`) et ses réponses à la nouvelle (`FromConsole::Pair`),
sans rien y lire, jusqu'à la dernière ou au bout de 30 s. Pendant
l'appairage, il répond aussi à la recherche d'une nouvelle console sur
le réseau local, qui ne connaît pas encore l'identifiant de
l'établissement (datagramme `appairage`). Un seul appairage à la fois
par relais ; il se ferme quand sa console part.

**Console qui appaire** (`apps/console/src/engine/consoles.rs`) : il lui
faut le rôle établissement et la clé d'établissement. « Appairer une
console… » engendre le code avec les rôles cochés, enseignant seul par
défaut (PAIR-3) ; un nouveau code remplace le précédent. Le code vaut
10 minutes et une seule console ; la troisième saisie erronée l'annule
(PAIR-7). Elle signe le certificat de la nouvelle console, l'inscrit
dans `consoles.json` (nom, rôles, date) et le dit à l'enseignant
(« Mme Martin a rejoint l'établissement »). La réponse part avant la
fermeture de l'appairage, sans quoi le relais ne la remettrait plus.

**Nouvelle console** (`apps/console/src/remote.rs`,
`Engine::join_establishment`) : à son premier lancement, « Rejoindre un
établissement » demande le code, le nom de l'enseignant et, au besoin,
l'adresse du relais (le port 47824 est ajouté s'il manque) ; sinon elle
cherche les relais qui attendent un appairage. Elle range son identité
(`console.json`, sans relais intégré, avec la partie publique de
l'établissement), la clé d'établissement si elle l'a reçue, la
configuration reçue (`configuration.json`) et les adresses du relais
(`relais.json`). Tout refus lié au code
se lit « Code d'appairage incorrect ou expiré. » (PAIR-8).

**Console jointe** (RELAIS-7) : une console sans relais intégré se joint
à celui de l'établissement par les adresses connues, la dernière jointe
d'abord, puis par la recherche locale de son établissement, comme un
poste (DECOUV-1). Elle s'y authentifie comme console, reçoit les mêmes
messages qu'une console embarquée et se reconnecte seule (1 à 10 s) ; le
panneau dit à quel relais elle est jointe, ou pourquoi elle ne l'est pas.
Elle ne propose aucune mise à jour aux postes, et sans la clé
d'établissement elle ne prépare pas de paquet d'installation.

**Retrait** (PAIR-5, PAIR-11) : la liste des consoles retirées
(`Revocations`, `surveo-identity`) est signée par la clé
d'établissement, avec un numéro qui croît à chaque retrait. La console
qui retire la garde (`retraits.json`) et l'envoie au relais
(`FromConsole::Revoke`) ; le relais la vérifie, garde la plus récente,
coupe aussitôt la connexion des consoles retirées et les refuse ensuite
(« console retirée de l'établissement »). Il la renvoie à chaque console
qui se connecte, et la console qui porte le relais la lui redonne à son
démarrage. Une console ne peut pas se retirer elle-même.

**Plusieurs consoles sur un relais** (MULTI-5) : tant qu'elles ne
partagent pas une séance, chacune ne touche qu'à la sienne.

- Les commandes d'une console portent des numéros tirés au hasard (sous
  2^52) : elle ne prend pas pour siennes les réponses faites à une autre.
- Elle n'envoie la fin de séance qu'à un poste resté dans une séance
  qu'elle a ouverte ; elle ignore le rendu ou la demande de fichier d'un
  poste d'une autre séance.
- Elle n'ouvre pas de séance dans une salle où un poste est dans la
  séance d'une autre console ; sa tuile dit « Autre séance ».
- Le relais garde le dernier état de chaque poste et le remet à une
  console qui arrive (7.4).

**Interface** : l'écran de premier lancement propose « Créer un
établissement » ou « Rejoindre un établissement ». Dans Administrer, la
carte « Consoles de l'établissement » (rôle établissement) liste les
consoles connues : celle-ci, celles qu'elle a appairées, celles que le
relais dit connectées et celles retirées, avec leurs rôles et leur état.
Elle porte le choix des rôles, le code en grand avec le temps qui reste,
l'adresse du relais et les saisies erronées, et « Retirer… » avec
confirmation. Le journal consigne le code engendré ou annulé, la console
appairée, retirée, et l'établissement rejoint.

**Tests** (`cargo test`, 165, et une mesure ignorée par défaut) : code et
échange (même code, autre code, message renvoyé dans l'autre sens),
nom signé dans le certificat, liste des retraits signée et croissante ;
recherche d'un relais pendant l'appairage seulement ; relais réel
(appairage refusé sans code ouvert, mauvais code, appairage puis
connexion, liste des consoles, retrait qui déconnecte puis refuse,
dernier état d'un poste remis à une console qui arrive) ; console (code
à usage unique, rôles accordés, clé remise au seul rôle établissement,
trois saisies erronées, expiration, appairer et retirer réservés au
détenteur de la clé, console rejointe retrouvée après un redémarrage,
séance d'une autre console laissée de côté) ; de bout en bout, une
seconde console rejoint l'établissement par le relais réel de la
première, s'y joint, voit le poste dans la séance de l'autre sans
pouvoir en ouvrir une dans sa salle, puis est retirée et refusée.

**Limites**

- Pas encore éprouvé avec deux vraies consoles sur deux postes : les
  tests passent par le relais réel, sur ce poste.
- Retirer une console qui détient la clé d'établissement ne l'empêche
  pas de fabriquer d'autres membres ; seule une nouvelle clé l'écarterait
  (question ouverte, SPEC.md 6.10).
- Les postes ne connaissent pas la liste des retraits : ils s'en
  remettent au relais, qui leur désigne d'ailleurs la console émettrice
  de chaque commande. La leur donner ne protégerait de rien tant que le
  relais n'est pas tenu à l'écart (chiffrement de bout en bout, SPEC.md
  6.10).
- Une console jointe dépend de celle qui porte le relais : fermée, plus
  de relais (relais d'établissement, étape 16).
- Le relais remet les rendus et les morceaux de fichier d'un poste à
  toutes les consoles ; seule celle de la séance les garde.
- Deux appairages ouverts sur un même réseau : la nouvelle console essaie
  chaque relais qui répond, et un essai sur le mauvais compte comme une
  saisie erronée sur celui-ci.

### 6.5 Plusieurs consoles sur une séance

Neuvième tranche de la phase 4. Version 0.9.0, protocole 9 : une console
0.8 et une console 0.9 se refusent ; les agents 0.5 à 0.8 se mettent à
jour par la console 0.9 (7.5).

**Règles couvertes** : MULTI-1 à MULTI-11 ; critères 7 à 10 du chapitre
6 de SPEC.md. Les outils techniques (ROLE-4) n'existant pas encore, une
console jointe du seul rôle technicien observe. Hors de la tranche : la
reprise de la séance par une autre console (question ouverte, SPEC.md
6.10) et la mise à jour des consoles (étape 10, 7.7).

**Principe** : la console responsable, celle qui a ouvert la séance,
reste seule à commander les postes et à tenir l'état de la séance. Les
autres consoles lui demandent ce qu'elles veulent y faire, par le
relais, comme pour la configuration (7.6) ; elle vérifie leurs rôles et
le fait en leur nom. En retour, elle leur envoie l'état de la séance à
chaque changement. Seule la vue en grand part directement de la console
jointe vers le poste : elle ne change rien à la séance.

**Protocole 9** (`crates/surveo-protocol`) :

- Entre consoles : `FromConsole::Peer { to, msg }`, vers une console ou
  toutes les autres, remis en `ToConsole::Peer { from, name, rights,
  msg }`. `PeerMsg` : `Session` (annonce d'une séance, ou sa fin),
  `Join` (avec l'état de la couche « écrans » de la console jointe),
  `Leave`, `Refused`, `State` (état de la séance, en JSON propre à la
  console), `Act` (action demandée) et `Done` (sa réponse), `Notice`
  (retour poste par poste d'une action faite pour la console jointe).
- `SessionAction` : `Screens`, `Message`, `Chat`, `HelpDone`, chacune
  avec les rôles qu'elle demande (MULTI-8).
- Vers les postes : `SessionInfo::with`, les noms des consoles jointes ;
  `ChatLine::author` et `MessageInfo::author`, le nom d'une console
  jointe qui a écrit (MULTI-9). Champs facultatifs, omis quand ils sont
  vides.
- `Command::rights` remplace `Command::right` : identifier un poste et le
  voir en grand demandent le rôle enseignant ou technicien.
- `Command::Focus` garde sa forme, mais la vue en grand devient un bail
  de la console émettrice : le poste en tient un par console.

**Relais** (`crates/surveo-relay-core`) : il remet les `Peer` sans les
lire, en y joignant le nom et les rôles lus dans le certificat de la
console émettrice.

**Console responsable** (`apps/console/src/engine/multi.rs`) :

- Elle annonce sa séance à toutes les consoles à son ouverture, à son
  attachement au relais et à chaque changement des consoles connectées,
  et sa fin à la clôture.
- Une console qui se joint doit avoir le rôle enseignant ou technicien,
  sinon elle est refusée. Admise, elle entre dans la liste des consoles
  jointes, qui n'est pas enregistrée : après un redémarrage de la
  responsable, chacune se joint de nouveau d'elle-même. L'arrivée est
  consignée au journal (« Console jointe à la séance », au nom de la
  console jointe) et dite à l'enseignant (« La console de Mme Martin
  s'est jointe à la séance ») ; la séance est renvoyée aux postes, dont
  l'indicateur nomme désormais la console jointe.
- L'état de la séance part vers les consoles jointes en JSON : la vue de
  la séance (`SessionView`) et celle des postes de sa salle
  (`StationView`), telles que la responsable les affiche. Il est comparé
  au dernier envoi chaque seconde et après chaque action d'une console
  jointe, et ne repart que s'il a changé.
- Une action demandée est vérifiée (console jointe à cette séance, rôle
  voulu), puis faite comme si l'enseignant l'avait faite, sous le nom de
  la console jointe : ses lignes et ses messages portent son nom, et
  n'effacent pas les messages non lus de la responsable. Le retour poste
  par poste lui revient (`Pending::guest`, `PeerMsg::Notice`).
- Les postes envoient leurs miniatures tant que l'une des consoles de la
  séance affiche les écrans ; chacune ne les montre que si elle les a
  affichées (MULTI-7).
- Une console qui quitte la séance, ou n'est plus connectée au relais,
  sort de la liste : départ consigné et dit, indicateur des postes mis à
  jour, miniatures arrêtées si plus personne n'affiche les écrans. Les
  actions d'une console jointe sans le rôle enseignant sont consignées
  (« Écrans affichés », MULTI-10).

**Console jointe** :

- Elle garde la séance annoncée dans chaque salle. Dans la salle
  choisie, l'interface le dit et propose de se joindre, si elle a le rôle
  enseignant ou technicien, pas de séance à elle, et que la responsable
  est connectée. Se joindre et quitter sont consignés à son propre
  journal (« Séance rejointe », « Séance quittée »).
- Elle montre la séance reçue de la responsable, avec ses propres
  écrans, sa vue en grand et ses lectures : les lignes de l'élève lues
  ici sont comptées par poste, et celles d'avant son arrivée comptent
  comme lues. Ses tuiles prennent de la responsable ce qui relève de la
  séance (restrictions, TP, fichiers, sondage, aide, diffusion). Une
  nouvelle demande d'aide ou un nouveau message d'élève lui sont
  signalés, comme à la responsable.
- Message, conversation, demande traitée et écrans passent par la
  responsable (`act`) ; un refus est dit à l'enseignant. Restrictions,
  pédagogie, diffusion, prolongation et clôture lui sont refusées ; une
  console jointe n'ouvre pas de séance.
- À son retour sur le relais, et chaque fois que la responsable annonce
  sa séance, elle s'y joint de nouveau, en disant si elle affiche les
  écrans. Responsable déconnectée : la séance reste affichée, avec un
  bandeau (MULTI-11). Fin annoncée : elle en sort (« La séance de M.
  Durand est terminée »).
- Le poste ne capture qu'une fois pour toutes les consoles : toute image
  de l'écran du poste vu en grand va à la vue, quel que soit
  l'identifiant qu'elle porte ; et l'image d'un poste de la séance sert
  à sa tuile, une par seconde, puisqu'un poste regardé en grand par une
  autre console n'envoie plus de miniatures. Sans rôle enseignant,
  ouvrir un écran en grand est consigné (« Écran vu en grand »).

**Agent** (`apps/agent/src/core.rs`, `comm.rs`, `main.rs`) : un bail de
vue en grand par console (`focus`, par console émettrice) ; la capture
dure tant qu'il en reste un, et ses images portent l'identifiant de l'un
d'eux. L'indicateur nomme les consoles jointes (« Ce poste est relié à
la séance de M. Durand, avec Mme Martin, jusqu'à 14:00. ») et s'élargit
d'autant, jusqu'à 1100 pixels, pour ne pas couper l'heure de fin. Le
panneau élève signe chaque ligne de son auteur et dit qui lit la
conversation (« M. Durand et Mme Martin lisent ce que vous écrivez
ici. ») ; un message porte le nom de qui l'a écrit.

**Interface de la console** (`ui/console`) : dans la barre du haut, la
séance d'une autre console et « Se joindre à la séance » (ou « Connexion
à la séance… »), puis pour la console jointe « séance de M. Durand » et
« Quitter la séance » à la place de « Prolonger » et « Clôturer » ; la
responsable y lit « avec Mme Martin ». La console jointe ne trouve, dans
la barre d'actions, que « Message » (rôle enseignant) et « Voir en
grand », et sous « Plus » « Identifier les postes » ; les bandeaux des
restrictions s'y lisent sans bouton, avec celui de la responsable
déconnectée ; le panneau montre TP, fichiers et sondage sans les
commandes, la diffusion sans aperçu ; la vue en grand n'a pas « Montrer
à la classe » ; un fichier glissé sur le plan n'est pas distribué. Dans
les conversations, une ligne d'une console jointe porte son nom, « Vous »
pour la console elle-même.

**Tests** (`cargo test`, 184, et une mesure ignorée par défaut) :
console (une console jointe annoncée, admise, nommée aux postes, qui voit
une restriction de la responsable, écrit sous son nom, reçoit le
message d'un élève et le lit pour elle seule, affiche les écrans pour
elle seule, regarde un écran en grand, se voit refuser restrictions,
ouverture et clôture, puis quitte ; responsable déconnectée puis
relancée, console jointe retrouvée avec sa couche « écrans », console
jointe reconnectée au relais, sortie de la séance à la clôture ;
technicien qui observe sans écrire, ses écrans et sa vue en grand
consignés ; console du seul rôle établissement refusée) ; agent (consoles
jointes et auteur des lignes et des messages) ; de bout en bout, à
travers le relais réel et un vrai agent, une seconde console se joint à
la séance, l'élève la voit nommée et lit sa ligne sous son nom, elle
regarde l'écran en grand sans rien changer chez la responsable, puis
quitte ; un technicien identifie un poste mais n'en liste pas les
applications.

**Vérifié dans l'interface réelle** (7 novembre 2026, Fedora 44, écran X
virtuel de 1920 × 1080 avec xfwm4, deux consoles, la seconde appairée,
et deux agents à écran factice, pilotés au clic) : bandeau « Séance de
M. Durand en cours dans cette salle. » et « Se joindre à la séance » ;
console jointe avec « Quitter la séance », « Message » et « Plus »
seulement ; indicateur de l'élève et barre de la responsable qui nomment
Mme Martin ; message de la console jointe affiché « Message de Mme
Martin », retour « Message : envoyé à 2 postes » chez elle, « Mme
Martin : … » dans les conversations de la responsable ; écrans affichés
sur la console jointe seulement ; vue en grand sur la console jointe,
puis sur les deux à la fois, la responsable gardant ses images une fois
la vue de l'autre fermée ; responsable fermée : bandeau sur la console
jointe, séance tenue par les postes ; responsable relancée : la console
jointe s'y retrouve seule ; panneau élève signé et « M. Durand et Mme
Martin lisent ce que vous écrivez ici. ». Deux défauts trouvés ainsi et
corrigés : l'indicateur coupait l'heure de fin une fois la console
jointe nommée ; la responsable relancée oubliait que la console jointe
affichait les écrans, dont les miniatures restaient figées.

**Limites**

- Pas encore éprouvé sur deux postes ni sous Windows : les essais
  passent par un seul poste.
- Le relais remet les images de la vue en grand d'un poste à toutes les
  consoles connectées, qui gardent celles dont elles ont besoin : jusqu'à
  6,4 Mbit/s par poste regardé et par console. À mesurer en salle.
- L'état de la séance repart en entier à chaque changement ; avec de
  longues conversations, il grossit. À mesurer sur une séance réelle.
- Une demande faite pendant que la responsable est déconnectée se perd
  sans réponse ; seul le bandeau dit pourquoi.
- Une console jointe relancée a oublié la séance : il faut s'y joindre de
  nouveau.
- Chaque console tient son propre journal d'audit : arrivées, départs et
  actions des consoles jointes sont au journal de la responsable, les
  vues en grand d'un technicien au sien.

## 7. Déploiement et relais

### 7.1 Prototype `relais`

Code dans `prototypes/relais/` (jetable). Mesure reproductible :
`./mesure.sh [agents] [durée en s]`.

**Composition**

| Binaire | Rôle |
|---|---|
| `keygen` | Crée un établissement de démonstration, les identités du relais, d'une console et de 300 agents, et 3 agents d'un autre établissement |
| `relay` | Relais : WebSocket sur TLS, authentification (6.1), annonce UDP sur le réseau local toutes les 2 s, relais des miniatures vers les consoles et des commandes vers les agents ; affiche son CPU et sa mémoire toutes les 5 s |
| `agent-sim` | N agents : trouvent le relais par son annonce, se connectent en sortie, envoient une miniature factice de 14 à 26 Ko par seconde, acquittent aussitôt chaque commande |
| `console-sim` | Console : envoie une commande par seconde à toute la salle, mesure l'aller-retour de chaque acquittement et le débit des miniatures, puis compare aux critères |

Choix techniques : Rust, tokio, WebSocket (tokio-tungstenite), TLS
(rustls avec le moteur *ring*), signatures Ed25519 (ed25519-dalek),
messages de contrôle en JSON, miniatures en trames binaires préfixées
par l'identifiant du poste.

**Mesures** (29 octobre 2026, Fedora 44, Intel Core i9-13900K, tout sur
la même machine)

| Scénario | Connexion et authentification | Aller-retour d'une commande | Miniatures | Relais |
|---|---|---|---|---|
| 30 agents, 30 s | Les 30 en 51 ms ; 1,6 ms par agent (médiane) | Médiane 0,4 ms, p95 0,6 ms | 30,0/s (0,62 Mo/s) | 0,2 % d'un cœur, 9 Mo |
| 300 agents, 20 s | Les 300 en 53 ms ; 19 ms par agent (médiane) | p95 2,0 ms, max 2,6 ms | 300/s (6,2 Mo/s) | 2 % d'un cœur, 57 Mo |

- Aucun acquittement manquant dans les deux scénarios.
- Les agents ont trouvé le relais par son annonce diffusée sur le réseau
  local (adresse réelle de la machine, pas seulement l'interface
  locale).
- Un agent de l'autre établissement est refusé avec un motif explicite
  (« membre d'un autre établissement »).

**Résultat** : critères atteints avec une marge d'au moins un facteur
10. L'architecture du chapitre 7 de SPEC.md (connexions en sortie vers
un relais, authentification par la clé d'établissement) est confirmée,
et un même relais peut servir plusieurs salles.

**Limites de la mesure**

- Tout tournait sur une seule machine puissante : la latence du réseau
  et un relais sur un portable modeste ne sont pas représentés. À
  refaire sur le réseau d'un établissement, avec le relais dans la
  console d'un portable (prototype `tauri`).
- L'annonce par diffusion ne franchit pas les réseaux séparés (VLAN) :
  attendu, c'est le rôle des autres niveaux de découverte (DECOUV-1).
- Miniatures factices en octets aléatoires ; leur taille réelle viendra
  du prototype `capture`.

**À reprendre dans l'implémentation**

- Canaux bornés entre le relais et chaque client : une console lente ne
  doit pas faire grossir la mémoire du relais. Pour les miniatures, ne
  garder que la plus récente de chaque poste.
- Plusieurs établissements sur un même relais hébergé (RELAIS-3) et
  retrait d'une console (PAIR-5), non traités par le prototype.
- Le relais voit le contenu qu'il relaie : la question du chiffrement de
  bout en bout (SPEC.md, 6.10) reste ouverte.

### 7.2 Prototype `tauri`

Code dans `prototypes/tauri/` (jetable), deux applications Tauri 2 :

| Application | Rôle |
|---|---|
| `console` | Console de l'enseignant. Elle **embarque le relais** du prototype 1 (RELAIS-1, relais dans la classe) et affiche le plan de salle avec les miniatures reçues. Sélection de postes, message avec retour poste par poste (RETOUR-1), identification des postes (SALLE-4), file des demandes d'aide (AIDE-1 à AIDE-4) |
| `eleve` | Panneau élève dans une vue web, côté agent (AGENT-3). Il se connecte au relais comme un poste, trouve le relais par son annonce, se reconnecte seul, envoie une miniature par seconde, affiche les messages et l'identification, transmet les demandes d'aide |

Pour cela, le cœur du relais du prototype 1 est passé dans sa
bibliothèque (`relay_core`), partagé par le relais autonome et la
console ; les commandes peuvent viser certains postes et porter un
texte ; un message `Help` va de l'agent aux consoles ; `agent-sim
--jpeg` envoie de vraies miniatures. Le prototype 1 passe toujours ses
critères après ce changement.

Les deux applications sont compilées pour Windows depuis Fedora (cible
`x86_64-pc-windows-gnu`) ; chacune pèse 17 Mo et doit être accompagnée
de `WebView2Loader.dll` (160 Ko), le lien avec le moteur WebView2 du
poste.

**Résultats** (29 octobre 2026)

| Vérification | Linux (COSMIC) | Windows (compte standard) |
|---|---|---|
| Console et panneau élève s'ouvrent | ✅ | ✅ WebView2 présent, aucun droit d'administration demandé |
| Postes trouvant la console par son annonce | ✅ 30 agents + panneau élève | ✅ 30 agents + panneau élève |
| Demande d'aide, « Traité », message avec retour par poste, identification | ✅ | ✅ |
| Antivirus | — | ⚠ Defender (SmartScreen) juge les deux exécutables non sûrs |
| Pare-feu | — | ⚠ autorisation demandée pour les deux applications, avec un mot de passe |

**Réseau réel** : la console tournant sur le poste Windows
(192.168.1.176), 30 postes simulés lancés depuis le PC Linux l'ont
trouvée par son annonce et s'y sont authentifiés en 52 ms. Avec 61
postes (30 simulés sous Windows, le panneau élève, 30 depuis Linux),
l'aller-retour d'une commande vaut 1,5 ms en médiane et 2,0 ms au 95ᵉ
centile, sans acquittement manquant. La console, relais compris,
consomme 0,1 à 0,5 % de CPU sous Windows. Cette mesure lève la
principale limite du prototype `relais` (7.1).

**Enseignements**

1. **WebView2 est disponible** sur le poste Windows de test, avec un
   compte standard : la console et le panneau élève peuvent être des
   applications Tauri.
2. **Signature indispensable** : après Avast (1.1, 2.1), Defender
   signale à son tour les exécutables non signés.
3. **Le relais dans la classe se heurte au pare-feu.** Une console qui
   embarque le relais reçoit des connexions : Windows demande alors une
   autorisation accompagnée d'un mot de passe, donc très probablement
   des droits d'administration. Sur un poste d'enseignant sans droits
   d'administration, les postes élèves ne pourraient pas joindre la
   console. À confirmer avec un compte standard dont le mot de passe
   diffère de celui de l'administrateur.
4. **Le panneau élève a aussi déclenché le pare-feu**, parce qu'il
   écoute les annonces du relais. Il vaut mieux inverser la découverte :
   le poste envoie une recherche sur le réseau local et le relais lui
   répond. Un poste élève n'aurait alors jamais rien à écouter.

**Limites**

- Poste Windows unique ; le cas d'un Windows sans WebView2 (Windows 10
  ancien) n'est pas testé. Le moteur peut s'installer par utilisateur,
  sans droits d'administration, à vérifier.
- Pas de paquet d'installation : les exécutables sont lancés tels quels.

**À reprendre dans l'implémentation**

- Découverte par recherche émise par le poste, réponse du relais.
- Autorisation du pare-feu accordée une fois à l'installation de la
  console (par un administrateur ou le service informatique), ou relais
  d'établissement ou hébergé quand elle est impossible.
- Signature du code dès les premières versions diffusées.

### 7.3 Prototype `antivirus`

Code (jetable) dans `prototypes/antivirus/`. Ce prototype ne produit pas
de binaire : il mesure la réaction des antivirus aux agents **déjà
construits** par les prototypes 2, 3 et 5, et établit la voie par
laquelle un logiciel légitime se fait reconnaître. Question et critère :
tableau de phase 2, ligne 6.

**Position de principe.** Surveo est libre et transparent (l'élève est
informé, le service informatique peut lire le code). On cherche donc à
**faire reconnaître** l'agent, pas à le dissimuler. L'empaquetage,
l'obscurcissement et l'anti-analyse sont écartés : contraires à la
transparence, mal notés par les éditeurs d'antivirus, et vains sur un
poste de salle géré. La voie retenue est la signature, la réputation, la
documentation et les exclusions décidées par l'établissement.

**Ce qui, dans l'agent, peut alerter un antivirus** — tout légitime,
chacun ressemblant pourtant à une famille d'indésirables : binaire
inconnu non signé (SmartScreen) ; capture d'écran répétée (`capture`) ;
lecture de texte pour le classifieur (`classifieur`, vu comme un
enregistreur de frappe — question ouverte SPEC.md 5.10) ; modification du
proxy de l'utilisateur et inscription au démarrage (`sans-admin`) ;
connexions sortantes vers le relais ; binaire MinGW (`capture.exe`),
réputation souvent mauvaise.

**Protocole** (détail dans `prototypes/antivirus/PROTOCOLE.md` et fiche
de test `fiche-test-windows.txt`). Les trois binaires non signés
(empreintes dans `empreintes.sha256`) sont soumis, sur Microsoft Defender
+ SmartScreen puis sur un antivirus d'établissement, dans trois états :
non signé, signé avec un certificat de test (effet d'une signature
valide, sans réputation — `signer-test.md`), signé avec le vrai
certificat du projet (effet signature + réputation). Résultats reportés
dans `resultats.md`, une ligne par poste × binaire × état de signature.
Les postes de salle sans droits d'administration (postes Région) se
testent sur place.

**Premiers constats déjà recueillis** par les autres prototypes, sur un
seul poste Windows, binaires non signés :

| Binaire | Antivirus | Réaction observée | Source |
|---|---|---|---|
| `capture.exe` | Avast | jugé suspect dès le lancement ; analyse non aboutie après 50 s | 1.1 |
| `sans-admin.exe` | Avast | exécutable non signé bloqué (désactivation nécessaire) | 2.1 |
| `sans-admin.exe` | Defender | aucune réaction | 2.1 |
| console et panneau élève (Tauri) | Defender / SmartScreen | jugés non sûrs (éditeur inconnu) | 7.2 |

Converge avec la question ouverte de VISION.md §7 et le critère de
crédibilité « exécutables signés » (§5) : **sur binaire non signé, le
blocage est déjà la règle**. La mesure qui reste à faire est celle du
binaire **signé**, condition du critère de réussite.

**Première passe systématique** (30 octobre 2026, poste Windows 11,
Defender 4.18.25080.5 + Avast 26.10.11201.1002, compte standard ;
relevé complet dans `prototypes/antivirus/resultats.md`) :

- SmartScreen signale les **trois** binaires non signés comme « éditeur
  non reconnu » — attendu ; mais la passe signé test (plus bas) montre
  qu'une signature quelconque ne suffit pas à le lever : il faut un
  certificat reconnu par SmartScreen et de la réputation.
- `capture.exe` : aucune réaction de l'antivirus (binaire déjà exécuté
  lors des tests précédents, donc en réputation locale ; à revérifier
  avec un hash neuf).
- `classifieur.exe` : envoyé à l'analyse cloud, sans blocage.
- `sans-admin.exe` : **mis en quarantaine par Avast sous le nom
  `IDP.Generic`, au moment où l'agent modifie le proxy de
  l'utilisateur** — pas au lancement. `IDP.Generic` est la détection
  comportementale générique d'Avast, connue pour ses faux positifs sur
  les binaires non signés qui touchent au réseau. C'est le blocage le
  plus dur observé jusqu'ici, et il confirme que **la modification du
  proxy par un binaire inconnu est le comportement le plus à risque**.

`IDP.Generic` étant une détection de réputation autant que de
comportement, une signature de test (auto-signée) ne la lèvera
probablement pas : seul le vrai certificat, plus la soumission du faux
positif à Avast, est attendu efficace. La signature de test reste utile
pour mesurer l'effet « signature valide » sur Defender et SmartScreen.

**Passe « signé test »** (même poste, 30 octobre 2026 ; certificat
auto-signé approuvé localement, signature `Valid` horodatée) : **aucun
effet favorable**. SmartScreen affiche toujours « Éditeur inconnu ».
Avast retient les trois binaires signés dans CyberCapture dès le
lancement puis refuse l'exécution, alors que le `capture.exe` non signé
déjà connu passe : la signature change le hash, et Avast juge sur la
réputation du hash, pas sur la signature. `sans-admin.exe` n'atteint
donc pas la pose du proxy : la persistance d'`IDP.Generic` reste à
mesurer. Defender, en mode passif derrière Avast sur ce poste, n'a pas
pu être mesuré.

**Passe « Defender actif »** (VM Windows 11 propre, sans antivirus tiers,
Defender actif, 30 octobre 2026 ; binaires non signés) : **aucun blocage
comportemental**. La capture d'écran, la pose du proxy (fixe **comme**
PAC) et l'inscription au démarrage ne déclenchent rien ;
`Get-MpThreatDetection` et `Get-MpThreat` sont vides. Le seul frein est
SmartScreen au premier lancement (« éditeur non reconnu »). Autrement
dit, le blocage dur sur la pose du proxy est **propre à Avast** ;
Defender, l'antivirus le plus répandu dans les établissements sans
produit tiers, laisse faire. Pour lui, la **signature et la réputation
suffisent**, il n'y a pas de comportement à corriger. (`classifieur.exe`
n'a pas pu s'exécuter, `onnxruntime.dll` absent du kit de transfert ; le
binaire a été chargé sans blocage mais sa lecture de texte n'a pas
tourné — à revérifier avec le bundle complet.)

**Voie de reconnaissance visée** (à confirmer par les mesures signées) :

1. **Signer en Authenticode**, avec horodatage, tous les exécutables
   distribués. Certificat **EV** = réputation SmartScreen immédiate ;
   **OV** = réputation qui monte avec les installations.
2. **Stabiliser la réputation** : éditeur constant, empreintes publiées,
   **soumission des binaires aux éditeurs** comme connus et sains
   (portail Microsoft ; formulaires de faux positif des autres).
3. **Documenter pour le service informatique** (comportement, chemins,
   empreintes, builds reproductibles — SPEC.md 7.10) pour qu'une
   exclusion soit posée en connaissance de cause.
4. **Mode déployé** : exclusion posée par l'établissement (stratégie de
   groupe, console de l'antivirus) ; voie la plus robuste.
5. **Module sensible** : rappeler que l'analyse est locale, que rien
   n'est exfiltré et que le modèle n'est pas livré par défaut (SPEC.md
   5.10) — argument d'acceptation.

**Ce qui reste à faire.** Defender actif et Avast ont été mesurés, en non
signé et en signé de test. La dernière inconnue est le **vrai
certificat** (autorité reconnue) : lève-t-il, avec le temps et le volume,
l'avertissement SmartScreen, et évite-t-il le blocage CyberCapture et
`IDP.Generic` d'Avast, après soumission du faux positif ? Restent aussi
non couverts un antivirus d'entreprise et un vrai poste de salle. Le
`classifieur.exe` est à retester avec son `onnxruntime.dll`. L'essentiel
est acquis — Defender ne bloque aucun comportement, Avast ne bloque que
sur réputation de hash — et la décision de spécification est portée par
SPEC.md (INST-7 et la décision datée du 7.9 : binaires signés,
reconnaissance par signature, réputation, documentation et exclusions de
l'établissement, jamais par contournement). La vérification au vrai
certificat reste à mener au jalon crédibilité (VISION.md §5).

### 7.4 Relais, découverte et installation de l'agent

Réalisés pour la séance minimale (1.2).

**Relais** (`crates/surveo-relay-core`), repris du prototype `relais`
avec ce que celui-ci laissait « à reprendre » :

- Il écoute sur le port TCP 47824, ou sur un port libre s'il est pris.
  Il accepte les consoles et les postes de son établissement, et route :
  une commande de console vers toute la salle visée ou les postes
  désignés, un message de poste vers toutes les consoles.
- Files bornées : 256 messages de contrôle par client ; pour les
  miniatures, seule la plus récente de chaque poste attend d'être remise
  à une console lente.
- Ping toutes les 10 s ; un client dont rien n'arrive pendant 30 s est
  tenu pour parti. Un poste qui se reconnecte remplace son ancienne
  connexion, sans annonce de départ.
- La console qui l'embarque s'y attache directement
  (`Relay::attach_console`) et reçoit les mêmes trames qu'une console
  distante, sans passer par le réseau. Une console appairée s'y connecte
  par le réseau (6.4).
- Il garde le dernier état annoncé par chaque poste et le remet, après
  la liste des postes, à une console qui arrive : une console jointe
  sait aussitôt quels postes sont dans une séance.
- Il garde la configuration de l'établissement la plus récente, signée
  par sa clé, la remet à chaque console qui arrive, et remet à la
  console qui l'embarque les demandes de modification des autres (7.6).
- Il dit aux consoles lesquelles sont connectées, avec leur nom et leurs
  rôles lus dans leur certificat, à chaque arrivée ou départ.

**Découverte** (`crates/surveo-net/src/discovery.rs`, DECOUV-1) : l'agent
essaie le dernier relais joint (`relais.json`), puis les adresses que la
console a inscrites dans le paquet, puis une recherche sur le réseau
local : il diffuse un datagramme UDP (port 47823) portant l'identifiant de
son établissement, sur l'adresse de diffusion de chacune de ses
interfaces, la diffusion générale et l'interface locale. Le relais de cet
établissement répond directement, avec son port. Le poste n'écoute
jamais : la réponse à un envoi passe les pare-feux. Un relais trouvé n'est
suivi que s'il s'authentifie au nom de l'établissement (DECOUV-2). Les
tentatives suivent un délai croissant de 1 à 10 s. Les niveaux 2
(indication publiée sur le réseau de l'établissement) et 4 (annuaire de
l'offre hébergée) ne sont pas faits.

**Installation de l'agent** (`apps/agent/src/setup.rs`, sans droits
d'administration) : lancé depuis un dossier qui contient
`surveo-rattachement.json`, l'agent se copie, avec le paquet et
`WebView2Loader.dll` sous Windows, dans son dossier
(`%LOCALAPPDATA%\Surveo\Agent`, `~/.local/share/surveo/agent`),
s'inscrit au démarrage de session (clé `Run` de l'utilisateur, fichier
`~/.config/autostart/surveo-agent.desktop`) et se relance depuis là. Un
verrou (`agent.lock`, qui porte le numéro du processus) garantit un seul
agent par compte. `--desinstaller` arrête l'agent en cours, retire
l'inscription et efface le dossier, donc le rattachement (INST-5) ; sous
Windows, l'effacement est différé de quelques secondes quand l'exécutable
installé se désinstalle lui-même. Options d'essai : `--sur-place` (sans
installation), `--dossier` (plusieurs agents sur un même poste),
`--ecran-factice N` (miniatures de démonstration).

### 7.5 Mises à jour

Cinquième tranche de la phase 4, avec les rôles (6.2) et le journal
d'audit (6.3). Version 0.5.0, protocole 5 : un agent 0.4 est refusé par
la console avec le motif « version incompatible ». C'est la première
version qui se met à jour par la console ; elle s'installe à la main une
dernière fois (SPEC.md, 7.9).

**Règles couvertes** : MAJ-1 pour les agents, MAJ-2 à MAJ-8 ; critères
6, 7, 9 et 10 du chapitre 7 de SPEC.md. Hors de la tranche : la mise à
jour des consoles (MAJ-1, MAJ-9, étape 10, 7.7) et le mode déployé par
l'établissement (MODE-1, étape 16). Depuis la tranche 6, seule la
console qui porte le relais propose les mises à jour (RELAIS-7).

**Clé du projet et versions signées** (`crates/surveo-identity`,
`release.rs`) : chaque programme livré est décrit par un texte JSON
{format, produit, système, version, taille, SHA-256}, signé en Ed25519
par la clé du projet, précédé de l'étiquette `surveo-release-v1`. La
signature porte sur ce texte exact : un champ qu'ajouterait une version
future ne l'invalide pas aux yeux d'un poste plus ancien. La partie
publique de la clé est inscrite dans le code (`PROJECT_KEY`) ; la clé
privée, créée une fois le 2 novembre 2026, est rangée hors du dépôt
(`~/.config/surveo/cle-projet.json`, lisible par son seul
propriétaire). L'outil `surveo-signer` la crée (`cle`), signe un
programme (`signer`, qui écrit `programme.maj` à côté) et vérifie le
résultat avec la clé inscrite (`verifier`). `scripts/build.sh` signe
l'agent de chaque système, le vérifie, et range les deux dans
`mises-a-jour/` de chaque archive ; sans la clé, il prévient et fait les
archives sans mises à jour.

**Versions qui se parlent** (`crates/surveo-net`, `handshake.rs`) : le
relais admet sa propre version du protocole et, pour un poste, les
versions qu'il sait mettre à jour (`MIN_UPDATABLE_PROTOCOL`, 5 pour
l'instant). Un poste se présente toujours, quelle que soit la version
du relais : un relais plus récent le met à jour, un plus ancien le
refuse et le dit à sa console (« poste d'une version plus récente que la
console… : installer la même version sur la console »). Le relais note
la version du protocole de chaque poste (`AgentPresence::protocol`) et
ne remet à un poste plus ancien que sa mise à jour, jamais une commande
de séance ni une image de diffusion. L'authentification, la commande
`Update`, l'acquittement, la demande de morceaux, les morceaux et
`AgentMsg::Updating` gardent leur forme d'une version à l'autre ; un
test fixe leur JSON (`update_messages_keep_their_shape`).

**Console** (`apps/console/src/engine/update.rs`) :

- Au démarrage, elle lit `mises-a-jour/` à côté de son exécutable (ou le
  dossier de `--mises-a-jour`) : chaque description doit être signée par
  la clé du projet, décrire un agent de sa propre version, et
  correspondre au programme (taille et empreinte). Ce qui est écarté est
  dit, avec le motif, dans la carte des mises à jour.
- Elle propose la version à chaque poste allumé plus ancien, sur le même
  système, une fois par connexion, sauf pendant une séance de la salle
  du poste (MAJ-4) — un poste trop ancien pour la rejoindre la reçoit
  quand même. Versions figées : rien n'est proposé avant la décision du
  référent, gardée dans `mises-a-jour.json` avec le réglage (MAJ-5).
- Le poste tire le programme morceau par morceau (`AgentMsg::Fetch`,
  256 Ko), que la console lit dans le fichier livré ; l'avancement vient
  des morceaux demandés, puis de ce que le poste annonce (prête,
  installation, échec). Le refus d'un poste (signature, système,
  version) et un échec sont signalés à l'enseignant et consignés.
- La version de l'agent de chaque poste est rangée avec la salle
  (`salles.json`) ; quand elle change entre deux connexions, le journal
  le dit (« Agent mis à jour en 0.5.1 (était en 0.5.0) »).
- Un poste d'une version plus ancienne du protocole ne rejoint pas la
  séance et n'est visé par aucune action de séance (MAJ-6).

**Agent** (`crates/surveo-update`, commun avec la console jointe depuis
l'étape 10, 7.7 ; `apps/agent/src/core.rs`) :

- À l'offre, il vérifie la signature avec la clé du projet, que la
  version est faite pour son système et plus récente que la sienne, et
  que le fichier proposé est bien celui que décrit la version signée ;
  sinon il refuse avec le motif, sans rien tirer (MAJ-2).
- Il tire le programme dans `maj/<version>.part`, redemande un morceau
  qui ne vient pas en 10 s, vérifie l'empreinte, puis range la version
  prête (`maj/surveo-agent-<version>`) avec sa description signée
  (`maj/prete.json`), revérifiée au démarrage suivant.
- Il l'installe dès qu'il n'est dans aucune séance : à la fin de la
  séance, ou au démarrage, avant toute connexion (MAJ-4). Il annonce
  d'abord l'installation à la console, après ce qui attendait d'être
  envoyé.
- Installation (`surveo_update::install`, sans droits d'administration, MAJ-3) :
  l'exécutable en cours est renommé (`surveo-agent.old`, ce que Windows
  permet pour un programme qui tourne), le nouveau prend sa place et se
  lance avec les mêmes options, plus `--apres-mise-a-jour`. Si la
  nouvelle version s'arrête dans les 3 s, l'ancienne reprend sa place et
  l'échec est annoncé ; sinon l'ancien agent s'arrête. Le nouveau attend
  jusqu'à 30 s que l'ancien rende le verrou, puis efface l'ancien
  exécutable. L'inscription au démarrage de session, qui désigne le même
  chemin, ne change pas.

**Interface** : espace Administrer, carte « Mises à jour des postes »
(versions livrées, réglage automatiques ou figées, décision, décompte
des postes allumés, à mettre à jour et en cours, versions écartées) et
liste des postes de la salle (système, version de l'agent, mise à jour).
Sur la tuile, une marque dit où en est la mise à jour, et un poste trop
ancien affiche « À mettre à jour » au lieu de son état.

**Tests** (`cargo test`, 148, et une mesure ignorée par défaut) :
versions signées (autre clé, description retouchée, champ ajouté),
compatibilité des certificats sans rôle, rôles signés ; admission des
versions du protocole ; relais réel (poste trop ancien ou plus récent
refusé avec ce qu'il faut installer, rôles joints aux commandes, seule
la mise à jour remise à un poste plus ancien) ; agent (version signée
tirée et gardée après un redémarrage puis écartée une fois installée ;
version non signée, d'un autre système, pas plus récente, ou fichier
échangé : refusés sans rien tirer ; arrivée abîmée signalée ; morceau
redemandé) ; console (proposition hors séance et une fois par
connexion, morceaux servis, avancement, version installée consignée ;
refus signalé ; versions figées puis décision ; poste d'un protocole plus
ancien tenu hors de la séance ; versions livrées vérifiées au
démarrage ; journal d'audit et export CSV ; rôles de la console qui a
créé l'établissement, rôles donnés à une console d'avant) ; de bout en
bout, un poste plus ancien dans une séance ne reçoit rien, puis à la
clôture tire la version à travers le relais réel et l'installe intacte,
et une console sans le rôle enseignant n'est pas obéie.

**Vérifié avec de vrais exécutables** (2 novembre 2026, Fedora 44,
écran X virtuel, console et agents sur le même poste, agents lancés
sans installation pour ne pas toucher l'agent réel du poste) : une
console 0.5.1, construite pour l'essai avec l'agent 0.5.1 signé par la
clé du projet, et un agent 0.5.0. L'agent reçoit la version à sa
connexion, la vérifie, remplace son exécutable, se relance avec les
mêmes options et revient en 0.5.1 en 3 s ; l'ancien exécutable et
`maj/` sont effacés ; la console le montre à jour et le journal dit
« Agent mis à jour en 0.5.1 (était en 0.5.0) ». Second agent 0.5.0,
versions figées : « Version 0.5.0 figée (la console livre la 0.5.1) » ;
séance ouverte, puis mise à jour décidée : « À mettre à jour en 0.5.1
après la séance », rien n'est envoyé ; à la clôture, la version part
dans la seconde et le poste revient en 0.5.1.

**Limites**

- Windows : le remplacement de l'exécutable en cours et la relance n'ont
  pas encore été éprouvés sur un vrai poste Windows.
- Une mise à jour ne remplace que l'exécutable de l'agent : une version qui aurait
  besoin d'un autre fichier (une autre `WebView2Loader.dll`) devrait le
  livrer autrement.
- La clé du projet n'a pas de remplaçante : perdue, il faudrait inscrire
  une nouvelle clé publique et réinstaller les agents à la main. Elle
  est à sauvegarder hors de ce poste. Volée, elle permettrait de signer
  du code pour tous les postes : à garder hors ligne quand la diffusion
  sera publique (étape 16).
- Un agent 0.4 ne sait pas se mettre à jour : passer à la 0.5 demande
  d'arrêter l'agent en cours sur chaque poste, puis de lancer le nouveau
  (LISEZMOI).


### 7.6 Reconfiguration d'une salle

Septième tranche de la phase 4. Version 0.7.0, protocole 7 : une console
0.6 et une console 0.7 se refusent ; les agents 0.5 et 0.6 se mettent à
jour par la console 0.7 (7.5).

**Règles couvertes** : RECONF-4 à RECONF-8 pour les salles, les plans
et les listes communes, entre consoles ; SALLE-2 d'une console à
l'autre. Hors de la tranche : la configuration de poste poussée aux
agents et le changement de relais (RECONF-1 à RECONF-3, étape 16),
plusieurs consoles sur une séance (MULTI-1 à MULTI-4, tranche 9, 6.5), la mise
à jour des consoles (étape 10, 7.7). Le découpage est consigné dans les
décisions (Architecture, SPEC.md 7.9).

**Configuration signée** (`crates/surveo-identity`, `SignedConfig`) :
{format, établissement, numéro, contenu}, signée en Ed25519 par la clé
d'établissement après l'étiquette `surveo-config-v1`. Le contenu est un
texte JSON, signé tel quel, comme une version (7.5) : un champ qu'y
ajouterait une version future ne l'invalide pas. Le numéro croît à
chaque modification ; relais et consoles gardent la plus récente.

**Contenu** (`apps/console/src/engine/config.rs`) : les salles, avec
pour chaque poste son numéro, son libellé, sa place et la version de
son agent (MAJ-8), et les listes communes de sites et d'applications.
Les listes de l'enseignant (`listes.json`) restent hors de la
configuration : elles le suivent, lui (WEB-4).

**Console qui porte le relais** : elle seule modifie la configuration.
À chaque changement, elle la signe sous le numéro suivant, l'enregistre
(`configuration.json`) et la donne au relais (`FromConsole::Config`) ;
elle la lui redonne en s'y attachant. Elle seule numérote un poste
nouveau et range son libellé et sa version : les postes ont le même
numéro sur toutes les consoles. Une console d'une version précédente
reprend au premier démarrage ses salles (`salles.json`) dans la
configuration numéro 1 ; `salles.json` n'est plus lu ensuite.

**Relais** (`crates/surveo-relay-core`) : il vérifie la signature,
garde la configuration la plus récente, la remet à toutes les consoles
(`ToConsole::Config`) et à chaque console qui arrive, après la liste des
retraits. La console qui l'embarque (`attach_console`) tient la
configuration : il lui remet les demandes des autres
(`FromConsole::Edit` → `ToConsole::Edit`, avec le nom et les rôles lus
dans le certificat de la demandeuse), et ne remet une réponse
(`FromConsole::Edited` → `ToConsole::Edited`) que si elle vient d'elle.
Sans elle, il répond lui-même « La console qui tient la configuration
de l'établissement n'est pas connectée. »

**Console jointe** : elle garde la configuration la plus récente qu'elle
reçoit, si elle est signée par l'établissement, et la retrouve à son
redémarrage ; l'appairage la lui remet déjà (6.4). Chaque geste sur un
plan devient une demande (`ConfigEdit` : créer une salle, changer la
taille d'un plan, placer ou retirer un poste, enregistrer ou supprimer
une liste commune). Elle la vérifie d'abord sur une copie, pour dire
aussitôt une erreur (« Place hors du plan », « Une salle porte déjà ce
nom »), puis l'envoie ; rien ne change chez elle avant la nouvelle
configuration. Une salle qu'elle a demandée est choisie dès qu'elle
arrive ; son identifiant est tiré par la demandeuse. Un refus revient
en retour d'action (« Le poste n'a pas été déplacé », avec le motif).

**Rôles** (RECONF-7) : la console qui porte le relais vérifie chaque
demande avec les rôles du certificat de la demandeuse (`ConfigEdit::right`
: placer, enseignant ; salles et plans, technicien ; listes communes,
établissement), et la console qui demande les vérifie aussi pour
répondre sans attendre. Sans le rôle technicien, l'interface n'offre ni
« Nouvelle salle… » ni « Plan » (ROLE-3).

**Journal** (RECONF-5) : la console qui porte le relais consigne la
création d'une salle, la taille d'un plan et les listes communes, au nom
de la console qui l'a demandé (« Salle créée (4 × 3) », C102,
M. Petit). Placer un poste n'y entre pas.

**Interface** : les fenêtres de filtrage web, d'applications interdites
et du mode examen proposent les listes communes sous « De
l'établissement », à côté de « Mes listes » ; avec le rôle
établissement, « Liste commune » s'y coche à l'enregistrement, et une
liste commune s'y supprime « pour tout l'établissement ». La carte
« Cette console » d'Administrer dit quelle version de la configuration
elle a, et si elle la tient.

**Tests** (`cargo test`, 174, et une mesure ignorée par défaut) :
configuration signée (contenu, numéro ou établissement retouchés) ;
relais réel (configuration plus ancienne ou d'un autre établissement
écartée, la plus récente remise à une console qui arrive, demande
remise à la console qui porte le relais avec le nom et les rôles de la
demandeuse, réponse qui ne vient que d'elle) ; console (postes numérotés
par la seule console qui porte le relais, chaque changement signé sous
le numéro suivant, configuration plus ancienne ou étrangère écartée,
retrouvée après un redémarrage ; demande d'une console jointe, erreurs
dites sans attendre, rôle vérifié par la console qui porte le relais,
refus rendu à l'enseignant, rien sans liaison ; salle créée par un
technicien, consignée à son nom et choisie à son arrivée ; listes
communes ; salles d'une version précédente reprises) ; de bout en bout,
une console technicien jointe au relais réel voit le poste sous le même
numéro, le place, crée une salle, et les deux consoles finissent avec
la même configuration.

**Limites**

- Pas encore éprouvé avec deux vraies consoles sur deux postes.
- Fermée, la console qui porte le relais n'emporte pas seulement le
  relais : plus personne ne modifie les plans. Avec un relais
  d'établissement autonome (étape 16), il faudra désigner qui tient la
  configuration (question ouverte, SPEC.md 7.10).
- Pas encore de renommage ni de suppression d'une salle, ni de poste
  changé de salle : la salle d'un poste vient de son paquet.
- Les postes ne reçoivent pas la configuration : ils n'en ont pas
  besoin tant que le relais est dans la console (étape 16).
- Le journal d'audit reste propre à chaque console : une modification
  demandée par une console jointe est consignée chez celle qui porte le
  relais.

### 7.7 Mise à jour des consoles

Dixième tranche de la phase 4. Version 0.10.0, protocole 10 : une
console 0.9 et une console 0.10 se refusent ; les agents 0.5 à 0.9 se
mettent à jour par la console 0.10 (7.5). La 0.10 est la première
console qui se met à jour : elle s'installe à la main une dernière fois
sur chaque console (SPEC.md, 7.9).

**Règles couvertes** : MAJ-1 pour les consoles, MAJ-9 à MAJ-12 ;
critères 11 à 13 du chapitre 7 de SPEC.md. Hors de la tranche : la
livraison des versions par un relais d'établissement autonome (question
ouverte, SPEC.md 7.10, étape 16).

**Principe** : la console qui porte le relais livre sa propre version à
chaque console jointe plus ancienne de son système, comme elle livre
l'agent aux postes ; la console jointe la vérifie avec la clé du projet,
la tire morceau par morceau et décide elle-même quand l'installer. Le
code qui vérifie, tire et installe est celui de l'agent, sorti dans le
crate `surveo-update`.

**Versions qui se parlent** (`surveo-net`, `handshake.rs`) : une console
jointe se présente avec sa version et son système (`ConsoleInfo`, champ
facultatif de l'authentification). Le relais l'admet pour sa seule mise
à jour si son protocole est plus ancien que le sien, à partir de
`MIN_UPDATABLE_CONSOLE_PROTOCOL` (10) ; une console plus ancienne est
refusée (« installer sur cette console la même version que la console
qui porte le relais »). Une console jointe qui reçoit le défi d'un
relais plus ancien que lui-même s'arrête là et le dit (« la console qui
porte le relais est d'une version plus ancienne… : installer sur la
console qui porte le relais la même version que celle-ci ») ; d'un
relais plus récent, elle se présente quand même. `connect_console` rend
la version du protocole du relais.

**Protocole 10** (`crates/surveo-protocol`) : `ConsolePresence` porte la
version, le système et le protocole de chaque console connectée.
`FromConsole::Update { to, msg }` et `ToConsole::Update { from, msg }`
portent un `ConsoleUpdate` : `Offer` (la version signée), `Refused`,
`Fetch` (un morceau), `Updating` (prête, en installation, échouée). Ces
messages, `ConsoleInfo` et les trames `Chunk` entre consoles ont une
forme figée depuis le protocole 10 ; un test fixe leur JSON
(`console_update_messages_keep_their_shape`).

**Relais** (`crates/surveo-relay-core`) : il remet une proposition et
les morceaux de la seule console qui l'embarque à une console jointe, et
les demandes d'une console jointe à elle seule. À une console d'un
protocole plus ancien, il ne remet que `ToConsole::Update` et les
morceaux qui lui sont destinés : ni liste des postes, ni configuration,
ni message d'une autre console, ni miniature ; et il ignore tout ce
qu'elle envoie d'autre. Les autres consoles la voient dans la liste des
consoles connectées, avec sa version.

**Console qui porte le relais** (`apps/console/src/engine/update.rs`) :

- Au démarrage, elle lit dans `mises-a-jour/` la console de sa version
  pour chaque système, vérifiée comme l'agent (signature, version,
  taille et empreinte). Une console jointe n'y lit rien.
- À chaque changement des consoles connectées, et chaque seconde, elle
  propose sa version à chaque console jointe plus ancienne de même
  système, une fois par connexion, que l'une ou l'autre soit en séance
  ou non, et quel que soit le réglage des versions des postes (MAJ-9).
  Elle sert les morceaux demandés depuis le fichier livré.
- Elle suit l'avancement de chaque console jointe (proposée,
  téléchargement, prête, installation, refusée, échouée) et la dit dans
  la carte « Consoles de l'établissement », avec la version de chaque
  console ; une console d'un protocole plus ancien, sans version à lui
  livrer, s'y lit « Version 0.10.1 trop ancienne : installez la console
  0.10.2 sur ce poste ».
- Elle consigne la proposition, le refus, l'échec, et la nouvelle
  version d'une console qui revient (« Console mise à jour en 0.10.1
  (était en 0.10.0) », sur la « console de Mme Martin ») ; un refus ou
  un échec est aussi dit à l'enseignant (MAJ-12).

**Console jointe** (`apps/console/src/engine/selfupdate.rs`) :

- Elle confie la proposition à `surveo_update::Updater` pour le produit
  console : signature du projet, système, version plus récente, fichier
  conforme à la version signée ; un refus est renvoyé avec le motif. La
  version est tirée dans `maj/` de son dossier, vérifiée, et gardée
  prête avec sa description signée, revérifiée au lancement suivant.
- Elle sait par la connexion si le relais parle un protocole plus
  récent. Alors elle n'ouvre pas de séance (« Cette console doit
  d'abord être mise à jour… ») et installe la version dès qu'elle est
  prête. Sinon, un bandeau propose « Redémarrer pour l'installer », et
  la version s'installe au lancement suivant, avant que la fenêtre
  s'ouvre. Jamais pendant une séance dont elle est responsable ou à
  laquelle elle est jointe : la version attend sa fin (MAJ-11).
- L'installation est celle de l'agent (`surveo_update::install`) :
  l'exécutable en cours est mis de côté, le nouveau se lance avec les
  mêmes options et `--apres-mise-a-jour`, attend le verrou
  `console.lock` que l'ancienne rend en s'arrêtant, et efface l'ancien
  exécutable. Si la nouvelle version s'arrête dans les 3 s, l'ancienne
  reprend sa place, l'échec est dit et la version oubliée : la console
  qui porte le relais la reproposera à la connexion suivante. Une seule
  installation à la fois.
- Le verrou `console.lock` est nouveau : une console qui le trouve pris
  hors d'une mise à jour tourne quand même, comme avant.

**Interface** : sous la barre du haut, dans tous les espaces, un bandeau
dit où en est la mise à jour de la console jointe (téléchargement,
version prête avec « Redémarrer pour l'installer », installation à la
fin de la séance, refus ou échec) ou qu'elle attend sa mise à jour ;
dans Administrer, la carte « Consoles de l'établissement » a une colonne
« Version », et la carte des mises à jour dit quelle console est livrée
aux consoles jointes.

**Construction** : `scripts/build.sh` signe aussi la console de chaque
système et la range dans `mises-a-jour/` de chaque archive, qui grossit
d'autant (environ 19 Mo compressés : 49 Mo pour Linux, 57 Mo pour Windows).

**Tests** (`cargo test`, 195, et une mesure ignorée par défaut) :
admission des versions d'une console ; forme figée des messages ; relais
réel (proposition et morceau remis de la console qui porte le relais à
la console jointe, demande remise à elle seule, proposition d'une autre
console écartée, console trop ancienne ou plus récente refusée avec le
remède ; une console plus ancienne ne reçoit que sa mise à jour) ;
`Updater` refusant une version de l'autre programme ; console qui porte
le relais (proposition une fois par connexion, en séance et versions
figées comprises, pas à une console de même version ou d'un autre
système ; morceau servi ; retour d'une console mise à jour consigné ;
refus et échec dits ; console trop ancienne sans version à lui livrer) ;
console jointe (version proche gardée pour l'enseignant puis installée
à sa demande, retrouvée au lancement suivant ; relais plus récent :
séance refusée, installation dès la fin de la séance, une seule à la
fois, échec dit ; version non signée, de l'agent ou plus ancienne
refusée) ; de bout en bout, à travers le relais réel, une console
jointe reçoit la version de la console qui porte le relais, la garde
prête et intacte, puis l'installe à la demande.

**Vérifié avec de vrais exécutables** (29 novembre 2026, Fedora 44,
écran X virtuel, deux consoles sur ce poste, appairées par un test
temporaire ; consoles 0.10.1, puis 0.10.2 et 0.10.3 en protocole 11,
construites pour l'essai et signées par la clé du projet) :

- Version proche : la console jointe 0.10.0 reçoit les 21 Mo de la
  0.10.1 en moins d'une seconde ; bandeau « Version 0.10.1 de la console
  prête » et « Redémarrer pour l'installer » ; la console qui porte le
  relais dit « Mise à jour prête : au prochain redémarrage de la
  console ». Au clic, la console se relance en 3 s avec l'exécutable de
  la 0.10.1, se joint de nouveau au relais, l'ancien exécutable et
  `maj/` sont effacés, et le journal dit « Console mise à jour en
  0.10.1 (était en 0.10.0) ».
- Relais plus récent, console jointe en séance : la version arrive,
  « elle s'installe à la fin de la séance » ; à la clôture, la console
  s'installe et revient en protocole 11.
- Relais plus récent sans version à livrer : bandeau « La console qui
  porte le relais est d'une version plus récente : cette console attend
  sa mise à jour », séance refusée, « Version 0.10.1 trop ancienne :
  installez la console 0.10.2 sur ce poste » chez l'autre ; la version
  livrée ensuite, la console s'installe d'elle-même et revient.
- Version prête, console fermée par sa fenêtre puis relancée : elle
  s'installe avant d'ouvrir sa fenêtre et revient en 0.10.3.

Deux défauts trouvés ainsi et corrigés : l'installation repartait à
l'échéance suivante pendant les 3 s où elle vérifie le démarrage de la
nouvelle version, d'où un faux échec consigné ; le bandeau d'une console
qui attend la fin de sa séance enchaînait deux deux-points.

**Limites**

- Pas encore éprouvé sur deux postes ni sous Windows : le remplacement
  de `surveo-console.exe` en cours n'a pas été essayé sur un vrai poste
  Windows. La mise à jour ne remplace que l'exécutable :
  `WebView2Loader.dll` reste celle de l'installation.
- Une console jointe d'un protocole plus ancien qui a une séance ouverte
  ne peut plus commander ses postes jusqu'à la fin de celle-ci : mettre
  à jour la console qui porte le relais pendant la séance d'une autre
  coupe cette séance de ses postes. Elle se termine d'elle-même à son
  échéance.
- La dernière version vue de chaque console est gardée en mémoire par la
  console qui porte le relais : relancée pendant qu'une console jointe
  se met à jour, elle ne consigne pas « Console mise à jour ».
- Un téléchargement interrompu par la fermeture de la console jointe
  reprend du début à la connexion suivante.

## 9. Interface et ergonomie

### 9.1 Charte visuelle

La charte est celle de la maquette validée (`maquette/console-surveo.html`),
reprise par les interfaces dans `ui/shared/base.css` sous forme de
variables CSS : la maquette et les interfaces partagent les mêmes noms et
les mêmes valeurs. Les deux palettes sont dans `ui/shared/light.css` et
`ui/shared/dark.css`.

- **Couleurs** : palette de GitHub, en thème clair et sombre classique.
  La console suit le réglage du système (`dark.css` importé sous
  `prefers-color-scheme: dark`) ; l'agent est toujours sombre (ACCES-3) :
  il importe `dark.css` après `base.css`, et ses fenêtres prennent le
  thème sombre de Tauri, barre de titre comprise. Sombre : fond `#0d1117`,
  surfaces `#161b22` et `#1c2128`, traits `#30363d`, texte `#e6edf3`,
  accent bleu `#58a6ff`. Clair : fond `#f6f8fa`, surfaces blanches,
  accent `#0969da`. Les états ont chacun leur couleur (vert « dans la
  séance », ambre « aide », rouge « retard ou perte », violet
  « restriction »), toujours doublée d'une icône et d'un texte
  (ACCES-4). La barre d'actions et les notifications restent sombres
  dans les deux thèmes.
- **Polices** : Atkinson Hyperlegible pour le texte, IBM Plex Mono pour
  les numéros et les heures, livrées avec l'application.
- **Icônes** : celles de la maquette, tracées au trait
  (`ui/shared/Icon.svelte`).
- **Une feuille de style par interface** : Vite livre d'un bloc le CSS de
  toutes les fenêtres de l'agent. Une fenêtre ne style donc son `body`
  que sous son nom (`body[data-window=…]`, posé par `ui/agent/App.svelte`) :
  sans cela, le fond sombre de la fenêtre de diffusion s'appliquait au
  panneau élève, illisible sous Windows en thème clair (5 novembre 2026).

**Décision** (31 octobre 2026, demande de l'utilisateur après les premiers
essais) : la palette vert-gris d'origine est remplacée par celle de
GitHub, dans la maquette puis dans les interfaces.
