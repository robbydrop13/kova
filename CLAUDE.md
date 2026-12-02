# Kova

Terminal Mac ultra-rapide en Rust + Metal.

Ce repo est public : rien de personnel dans un fichier suivi, et un exemple pris dans une conversation est reecrit de facon generique avant d'atterrir dans `skill/SKILL.md` ou ailleurs.

## Stack

- **Rust** — langage principal
- **Metal** — rendu GPU natif macOS
- **AppKit** : fenêtre et events (via `objc2`), et la sidebar (vue native `drawRect:` à côté de la vue Metal)
- **CoreText** — glyph shaping
- **`vte`** — parsing séquences VT

## Architecture

- Un arbre binaire de splits par tab
- Un PTY par terminal pane
- Atlas de glyphes sur GPU

## État

Voir `roadmap.md` pour le détail des versions et l'avancement.

## Upstream / Sync avec le projet de Micka

Ce repo est le fork `robbydrop13/kova` (remote `origin`). Il part de la base du projet de Micka, qui **continue de développer activement** sa version, configurée comme remote `micktaiwan` (`git@github.com:micktaiwan/kova.git`).

Attention, la vérification de mise à jour (`src/update_check.rs`) interroge toujours les releases de **`micktaiwan/kova`**, pas celles d'`origin` : une release faite ici ne se signale pas dans l'app, et une release de Micka s'y annonce même si ce fork ne l'a pas encore reprise.

On voudra **récupérer et synchroniser régulièrement ses avancées** dans le futur :

```bash
git fetch micktaiwan
git log --oneline main..micktaiwan/main   # voir ce qui est nouveau chez lui
git merge micktaiwan/main                  # ou rebase, en gardant nos ajouts par-dessus
```

Nos ajouts propres à garder par-dessus sa base : file drag-and-drop, `cmd+1..9` compatible AZERTY, copie clipboard via `writeObjects`. Ne pas réintroduire ce qui n'est **pas** dans sa base courante (ex. entitlements caméra / screen-capture) : on s'aligne sur son projet.

## Build

- Le target directory Cargo est **global** : `~/.cargo/target` (pas `./target`)
- Le binaire release se trouve donc dans `~/.cargo/target/release/kova`
- **Le seul binaire à lancer** (`kova render`, `kova ask`, `kova doctor`) est celui de l'app installée, `/Applications/Kova.app/Contents/MacOS/kova`. Jamais un binaire trouvé sous un dossier `target/` : périmé, il ne connaît pas la sous-commande et démarre l'app entière (18/11/2026, deux Kova lancés ainsi depuis un `./target/release/kova` du 30/04). Voir `docs/render.md`
- **Build** : **toujours** utiliser `./build.sh`, même pour vérifier que le code compile. Ne jamais lancer `cargo build` directement — le binaire ne serait pas copié dans le bundle `/Applications/Kova.app` et l'app ne serait pas mise à jour.
- `build.sh` fait : cargo build → copie du binaire + Info.plist dans le bundle → codesign du bundle entier (nécessaire pour que macOS conserve les permissions TCC entre les builds). L'identité de signature est UNE identité épinglée dans `~/.config/kova/sign-identity` (`./build.sh --pin <nom ou SHA-1>`, une fois) : sans épingle ou si elle a quitté le trousseau, arrêt avec code 3, jamais de repli ad hoc, `KOVA_SIGN_IDENTITY` arrête le build ; après signature, l'exigence désignée est comparée à celle de l'épingle (code 4 si elle diffère). Les autorisations macOS sont liées à cette exigence : le 15/11/2026 elles étaient données à un certificat et les builds signés par un autre, d'où les demandes répétées. Avant de changer d'épingle, lire à quelle signature les autorisations sont liées (`kova doctor`, ou la colonne csreq de la base TCC système). `kova doctor` montre la signature et les autorisations du Kova qui tourne (README, « Signing identity and macOS permissions »).
- **Le Kova qui tourne a-t-il le dernier build ?** Comparer son heure de lancement avec celle du binaire : `ps -axo pid=,lstart=,comm= | /usr/bin/grep Kova.app/Contents/MacOS/kova` et `ls -lT /Applications/Kova.app/Contents/MacOS/kova`. Ne pas passer par `pgrep` : depuis un appel Bash de Claude Code, `pgrep -l kova` n'a rien affiché alors que Kova tournait, et le `ps -p $(pgrep …)` qui suit échoue sur un argument vide. Même chose pour une app hôte qui lie la bibliothèque : elle ne reçoit un correctif qu'une fois son addon reconstruit contre `~/.cargo/target/release/libkova.a` et l'app relancée.

## Installation

```bash
mkdir -p /Applications/Kova.app/Contents/MacOS /Applications/Kova.app/Contents/Resources
cp Info.plist /Applications/Kova.app/Contents/
cp assets/kova.icns /Applications/Kova.app/Contents/Resources/
./build.sh
```

## Release

`/release <major|minor|patch>` — skill Claude Code qui bump la version dans Cargo.toml + Info.plist, commit avec un message basé sur le changelog, tag `vX.Y.Z`, push, et crée une GitHub release.

## Logs

`~/Library/Logs/Kova/kova.log` (level INFO par défaut, configurable via `RUST_LOG`, ex. `RUST_LOG=debug`).

## Notes techniques

- `notes/pty-spawn.md` — pourquoi `Command + pre_exec` plutôt que `posix_spawn` ou `fork` brut pour le controlling terminal
- `docs/side-panel.md` : le panneau de droite (une `WKWebView`, `src/window/side_panel.rs`), miroir de la sidebar : artefacts, sites et fichiers `.md` / `.html` ouverts au Cmd+clic, par le bouton Open d'une carte `kova ask --decision`, ou par l'IPC `open-panel`. Store web persistant (les logins restent), markdown rendu par Kova sans HTML brut. La bibliothèque lie désormais WebKit (`include/kova.h`).
- `docs/links.md` : un seul module de liens, `src/links.rs` (URL, chemin de fichier local que le volet montre, `CLA-123`, `#12345`, lien markdown), utilisé par le chat, les cartes du Cockpit, En cours, Fait, le bandeau, les fiches de décision et la carte `kova ask` ; un seul `links::open`, toujours vers le volet. Règle de Robin : aucun chemin de fichier local qu'il ne puisse ouvrir. Tout nouveau texte affiché dans une page passe par `links::linkify_refs`, jamais par un `esc` seul. Le sujet d'un ticket ou d'une PR que le texte ne dit pas est ajouté à l'affichage, grisé, depuis le cache `[links] refs_file` (`src/refs.rs`) : on ne demande plus à l'agent de l'écrire, et on ne modifie jamais le transcript.
- `docs/render.md` : `kova render` (`src/render_cli.rs`) écrit le Cockpit, le chat et les fiches de décision en HTML sans fenêtre ni Kova lancé, à partir des JSON d'`attn` ou d'un transcript ; `scripts/render-shot.sh` en fait un PNG (Chrome headless). C'est la preuve visuelle d'un changement de page : avant et après, sans demander à Robin de relancer.
- `docs/chat-mode.md` : le chat du Cockpit (les panes restent des terminaux), colonne de gauche ouverte par défaut, masquée ou montrée par le bouton Chat ou `toggle-chat`, `cmd+option+t` (pas `cmd+option+c`, pris par le presse-papier d'Alfred), une `WKWebView` posée sur la colonne (`src/window/chat_view.rs`) qui montre le transcript Claude en direct (`src/chat/`, pur et testé, règles de lecture du JSONL et de lisibilité de KovaLink), une saisie qui ne tape dans le PTY que sur un prompt vide et au repos, et les `kova ask` et prompts de permission du pane en cartes. Une source de plus de texte tapé dans un PTY (voir Pièges) : la saisie du chat, assainie (`chat::input::sanitize`) et collée.
- `docs/cockpit.md` : le Cockpit (entrée en tête de la liste des panes, à la place du bloc `Needs you`), une `WKWebView` sur la zone des panes (`src/window/cockpit_view.rs`) rendue en Rust par `src/cockpit.rs` (pur, testé) : entrées attn `now` et `point` plus les besoins en direct, par priorité, brouillons à valider ou corriger, chat du chief à gauche via `chat_target`. Le texte d'une correction part dans un seul élément d'argv `--text=...` (`attention::clean_text`), jamais en mot isolé ; Kova n'envoie rien lui-même.
- `docs/sidebar-spec.md` : le mode sidebar (menu View, `cmd+option+s`, `[layout]` dans la conf), en v3 une vue AppKit native (`src/window/sidebar_view.rs`, SF Pro, tuiles arrondies, `NSScrollView`) posée à gauche de la vue Metal dans un conteneur : `KovaView::apply_layout` répartit la largeur, la vue Metal ne réserve plus rien pour la sidebar. Le modèle (`src/window/sidebar_model.rs`) est reconstruit à chaque tick et la vue ne se redessine que s'il a changé. Tuiles façon KovaLink avec actions au survol et au clic droit, la pilule Next (le bouton de Cmd+J) et la question d'un prompt de permission lue à l'écran (`src/prompt_preview.rs`, grammaire du daemon KovaLink, fixtures dans `tests/fixtures/prompt/`). `sidebar_width` est en points (200..520). Deux icônes à gauche de la ligne du Next pill basculent la liste entre les panes et les **routines locales** (`src/routines.rs` : les agents launchd qui lancent `~/.claude/routines/run-routine.sh`, repérés par ce qu'ils exécutent et non par un préfixe de label). Cette vue est en lecture seule (un clic ouvre la ligne sur son dossier de travail, ses outils MCP, ses `--add-dir` et son prompt ; rien ne lance ni n'arrête quoi que ce soit), en anglais comme tout l'UI de Kova, et signale ce qui ne tournera jamais (plist non chargé, prompt manquant) en distinguant ce qui est éteint exprès (`.done`, plist renommé en `.plist.disabled`) ; `routines::snapshot` sert un cache rafraîchi sur un thread, au plus toutes les 30 s et seulement quand la vue est ouverte, donc le tick ne shell-out jamais. Les changements de layout faits à chaud vont dans `~/.config/kova/prefs.json`, qui prend le pas sur `[layout]` de `config.toml` au chargement : Kova ne réécrit jamais le TOML.
- `src/harness.rs`, `src/harness_page.rs`, `src/window/sidebar_harness.rs` : la vue Harness de la sidebar (4e icône, `sliders`), l'arbre des fichiers qui pilotent les sessions d'agents (règles, skills, agents, hooks et réglages, prompts de routines, mémoires), lu dans `~/.config/kova/harness.toml` ou un jeu par défaut sous `~/.claude`, et l'éditeur du panneau de droite qui les enregistre. Kova n'écrit qu'un fichier que l'arbre liste et que le panneau montre, et refuse si le fichier a bougé sur disque depuis la lecture (`harness::save`) : c'est la seule page du panneau qui écrit sur disque, ne pas élargir ce qu'elle peut viser. Spec : `docs/sidebar-spec.md` 3.7.6, `docs/side-panel.md` § Harness files.
- `src/theme.rs` : l'apparence de toute l'app, Clair, Sombre ou Système (menu View, `cmd+option+l` qui fait le tour, action `cycle-theme`, `theme` dans `prefs.json`). Sombre est le terminal de `config.toml` ; Clair pose une palette claire (ANSI à 4.5:1 au moins sur blanc) par-dessus, et la sidebar suit le fond comme avant (`tokens::set_background`). Système lit l'apparence de macOS une fois par seconde depuis le timer de l'app. Les cellules du terminal gardent du RGB résolu : un changement les recolore (`TerminalState::recolor`), le Cockpit et le chat changent leurs variables CSS sur place (`theme::restyle_script`, brouillons et scroll gardés) et les pages rendues par Kova dans le panneau se redessinent, quand `theme::generation` bouge.

- **Layout du Cockpit, décidé le 10/11/2026** : le volet de droite flotte par-dessus le Cockpit et les panes ; la colonne de chat du Cockpit, elle, ne flotte pas : elle prend son tiers et la liste d'actions se range à sa droite. Une demande « le chat passe par-dessus » a été mal lue deux fois (4a9ae9b, ad3ced9, tous deux annulés) : ne pas y revenir sans une demande explicite et sans ambiguïté sur la colonne de chat elle-même.

## Pièges récurrents

- **Bytes vs chars** — Les cellules du terminal sont indexées par colonne (1 Cell = 1 char), mais les `String` Rust sont indexées par byte. Ne JAMAIS faire `&text[i..i+n]` sur du texte issu des cellules (contient des emoji, box-drawing, etc.). Toujours travailler avec `Vec<char>` ou itérateurs de chars quand on manipule des positions de colonnes.

- **Découpe de texte en f32** — Un texte aligné à droite part de `max_x - n × cell_w`, donc sa dernière cellule finit pile sur `max_x` en arithmétique exacte, jamais en f32 : un dépassement d'un ulp faisait disparaître le dernier caractère (deux colonnes du switcher affichaient `2.1.22` et `2.1.228` pour la même chaîne). Tout test de dépassement de marge passe par `glyph_fits` (`src/renderer/mod.rs`), qui tolère un quart de pixel — ne jamais recomparer `x + cell_w > max_x` en dur.

- **Une notif de bureau qui s'affiche ne prouve pas que son clic marche** — `terminal-notifier` 2.0.0 ne parle que `NSUserNotification`, l'API dépréciée depuis 10.14 (`nm` sur son binaire ne montre que ça). Sur macOS 26 la bannière est bien livrée, mais le mécanisme qui relance l'app au clic est mort : son `-execute` ne tourne jamais, en silence. Symptôme : « cliquer la notif ne fait rien », et le diagnostic part à tort vers le socket ou la commande. Kova poste donc ses notifications lui-même (`src/notification.rs`, commande IPC `notify`) : le pane id voyage dans le `userInfo` et le clic est traité dans le process, sans helper externe. Toute action au clic passe par là — ne jamais la rebrancher sur un notifier tiers sans avoir vérifié qu'il utilise `UNUserNotificationCenter`.

- **Tout ce que Kova retape dans un PTY vient d'ailleurs et se valide avant** — la ligne pré-tapée à la restauration (`src/session.rs`, `restore_command`) est fabriquée à partir de deux sources que Kova n'écrit pas : le `sessionId` de `~/.claude/sessions/*.json`, et `last_command`, que n'importe quel programme peut poser en imprimant un OSC 7777 sur son propre tty. Un `\n` dans la première suffit à faire partir une commande sans que personne n'appuie sur Entrée. D'où deux gardes à ne pas retirer : `is_safe_session_id` (`src/claude_session.rs`) refuse tout ce qui sort de `[A-Za-z0-9_-]`, et `last_command_slot_open` (`src/terminal/`) n'accepte qu'un seul OSC 7777 par OSC 133;C, celui que le hook `preexec` du shell envoie — la sortie d'une commande qui tourne n'a plus le droit de nommer la commande suivante. Toute nouvelle source de texte injecté passe par la même question : qui peut l'écrire ? Troisième source depuis, même garde : la reprise d'une session fermée depuis la palette de recherche (`src/claude_history.rs`) prend l'id dans le **nom du fichier** de transcript, donc un nom de fichier posé par n'importe qui dans `~/.claude/projects/` — il passe par `resume_command`, qui refuse tout id hors `[A-Za-z0-9_-]`, à l'indexation comme à l'ouverture. Quatrième source, de l'autre côté de la bibliothèque : l'option `command` de `kova_pane_new` (`include/kova.h`) vient de l'app hôte (Kana) et part avec Entrée sans aucune garde de Kova — c'est l'hôte qui en répond, et un `\n` dedans lance une seconde commande. Cinquième source : le message de livraison tardive de `kova ask` (`src/ask.rs`), retapé dans le pane de l'agent qui a posé la question ou passé en argument à `claude --resume` dans un nouvel onglet. Il porte deux textes que Kova n'écrit pas : la question, envoyée par n'importe quel process qui atteint le socket, et la réponse que l'utilisateur tape sur la carte. Tout caractère de contrôle y devient une espace (`late_answer_message`, pas seulement `\n` : un `^U` effacerait la ligne), la ligne est quotée pour zsh (`resume_line`), l'id de session passe par `is_safe_session_id`, et le pane n'est visé que s'il fait tourner la conversation de l'agent (`pane_holds_session`). Sixième source, du même côté : `answer-ask` (`src/ipc.rs`), par quoi KovaLink répond à une carte depuis le téléphone. Le bouton n'est pas une chaîne libre du client (`accepts_external_answer` exige qu'il soit l'un de ceux que la question déclare, parce que c'est lui que l'agent relit), et le texte libre, plafonné à 8 Kio, repasse par les mêmes gardes que celui de la carte. Septième source : le bouton Lancer d'une question handoff (`kova ask --run <name>`, `src/handoff.rs`) tape et lance une commande dans un nouvel onglet. Le demandeur n'envoie qu'un nom ; la commande est lue dans `~/.config/kova/handoff.toml`, hors de tout repo, à chaque affichage et à chaque lancement, et `parse` refuse une commande sur plusieurs lignes ou avec un caractère de contrôle. Ne jamais ajouter à la question un champ qui porte une commande. Huitième source : la saisie du mode chat (`src/window/chat_view.rs`), texte libre de l'utilisateur. Les caractères de contrôle sont retirés sauf tab et `\n` (`chat::input::sanitize`, donc pas de `\x1b[201~` pour sortir du collage), 8 Kio au plus, collé (bracketed si Claude l'a demandé, sinon les `\n` deviennent des espaces) puis Entrée 300 ms après, seulement si Claude est au premier plan, au repos, prompt `❯` vide, et l'Entrée n'est écrite que si le prompt montre encore le texte collé.

- **`NSApplication::windows()` liste des fenêtres qui ne sont pas les nôtres** : panneaux AppKit, porteurs de tooltip, etc. Caster leur `contentView` en `KovaView` sans vérifier lit les ivars d'une autre classe : le `Vec` de tabs obtenu portait un pointeur nul, et `Cmd+J` a segfaulté dans `Tab::for_each_pane` avec `self = 0` (crash du 2026-08-14, v1.9.0). `kova_view` (`src/app.rs`) demande maintenant `isKindOfClass` avant de caster — passer par lui, jamais par un cast direct. Depuis la sidebar AppKit, le `contentView` est un conteneur : la `KovaView` est une de ses sous-vues, et `kova_view` la cherche là.

- **Un deuxième Kova démarre sans tabs, et ce n'est ni la conf ni le fichier de session** — la première instance verrouille `~/.config/kova/session.json` (`owns_session`, `src/session.rs`), les suivantes ouvrent une fenêtre vierge et ne sauvent rien. Le log le dit en clair : « Another Kova owns … : this instance starts fresh and will not save its session ». Symptôme trompeur : on relance `kova &` alors qu'un Kova tourne encore, on ne retrouve pas ses tabs, et le diagnostic part vers la lecture de la conf. Lire `~/Library/Logs/Kova/kova.log` avant de chercher ailleurs.

- **Des caractères bizarres au collage (`€` → `‚Ç¨`, `é` → `√©`) ne viennent pas du pasteboard** — c'est de l'UTF-8 relu en Mac Roman, et le coupable est `pbcopy` lancé sans locale : une app GUI n'hérite d'aucun `LANG` de launchd, donc sans rien faire tous les shells de Kova tournent en locale C. Le diagnostic partait à tort vers `copy_to_pasteboard` (`src/window/mod.rs`). Kova pose maintenant `LANG=<locale système>.UTF-8` à chaque shell (`shell_lang`, `src/terminal/pty.rs`), comme Terminal.app. Vérifier `echo $LANG` dans un pane avant de chercher ailleurs.
  **Le même bug a mordu une seconde fois, ailleurs, le 27/10/2026** : `pbcopy` n'est pas lancé seulement par les shells, Kova le lance lui-même pour OSC 52 (`copy_to_clipboard`, `src/terminal/parser.rs`), et cet enfant-là porte l'environnement de l'app, pas celui d'un pane. `LANG` sur les shells n'y change donc rien : tout texte copié par un programme du terminal (la TUI de Claude Code, un `tmux`, un éditeur) arrivait en Mac Roman dans le presse-papier. Symptôme trompeur : « copier depuis le fil Kova casse les accents » alors que la sélection de Kova (`copy_to_pasteboard`, NSPasteboard) et la frappe au clavier sont intactes, donc seuls les textes **collés** ressortent abîmés, jamais ceux tapés à la main. Le correctif force `LC_ALL` (et non `LANG`, pour gagner sur ce qui est hérité) sur ce `pbcopy`, via `utf8_lang` (`src/terminal/pty.rs`), qui rend toujours une locale UTF-8. Règle générale : **tout enfant dans lequel Kova écrit son propre texte doit recevoir une locale UTF-8** ; l'environnement d'une app GUI n'en a aucune. Reproduction en une ligne : `printf 'Côté' | env -i /usr/bin/pbcopy && pbpaste`.

- **Une ligne de sidebar qui survole bien mais ne clique pas : `mouse_down` ne l'a pas armée** — dans la vue liste (`src/window/sidebar_view.rs`), `mouse_up` n'appelle `activate` que si `mouse_down` a posé `sh.pressed`. Une nouvelle cible absente de cette liste passe le hit-test, s'allume au survol, prend le curseur main, et ne fait rien au clic : aucune erreur, aucun log, le diagnostic part vers le hit-test ou le handler alors que les deux sont bons. La règle est isolée dans `arms_press` et couverte par un TU qui énumère les cibles : **toute nouvelle ligne cliquable s'ajoute aux deux**. Seuls les headers et les tuiles s'en passent, parce qu'ils s'arment eux-mêmes (un appui peut devenir un drag).

- **Le premier octet d'un shell n'est pas son prompt** — un thème à instant prompt (powerlevel10k) dessine un prompt bidon tout de suite, finit de sourcer le rc, puis l'efface et redessine le vrai. Ce que Kova tape entre les deux est écho là où il est tombé *et* rejoué dans le redessin : la ligne de reprise apparaissait deux fois, et le diagnostic part vers une double injection alors qu'il n'y en a qu'une (une seule est dans le buffer, l'autre est du texte mort). `inject_pending_command` (`src/surface.rs`, depuis que le terminal est une bibliothèque) attend donc que la sortie du PTY se taise 250 ms, avec un plafond à 5 s pour un shell qui ne se tait jamais. Ne pas rebrancher ça sur un OSC 133;A : un shell sans intégration n'en envoie aucun et la ligne ne serait jamais tapée.

- **`KERN_PROCARGS2` ne tronque pas, il rend la fin** — un buffer plus petit que la zone d'arguments reçoit ses derniers octets, pas les premiers : un process dont l'environnement dépasse la taille du buffer se fait nommer d'après un fragment de variable (`cargo test` s'appelait `CARGO_PKG_AUTHORS=`). `proc_args` (`src/terminal/pty.rs`) lit donc toute la zone dans un buffer `KERN_ARGMAX` alloué une fois — ne pas revenir à un petit buffer « parce qu'on ne veut que argv[0] ».

- **Un pane qui n'enregistre plus son transcript : Kova a été lancé depuis un shell où Claude tournait** — la bannière au-dessus du prompt le dit en une ligne facile à rater (« Transcript saving is off, inherited CLAUDE_CODE_CHILD_SESSION marker »). Kova hérite alors de tout le jeu `CLAUDE_CODE_*` de la session qui l'a lancé et le passe à **chaque** pane : les Claude s'y croient sous-sessions d'une conversation qui n'est pas la leur, n'écrivent aucun transcript et ne s'inscrivent nulle part. Le 16/10/2026, des heures de conversation ont été perdues comme ça. `Pty::spawn` retire donc la famille entière avant de lancer le shell (`inherited_agent_vars`, `src/terminal/pty.rs`) : un pane est un terminal neuf, pas un enfant de qui a démarré Kova. Reste la règle de lancement : relancer l'app depuis Spotlight, le Dock ou `open -a Kova`, jamais en exécutant le binaire depuis un pane. Vérifier avec `ps eww -p <pid de kova> | tr ' ' '\n' | grep CLAUDE_CODE`.

- **« Un pane se focus tout seul » : la ligne `IPC: focused pane N` ne prouve pas l'IPC** — elle est écrite par `ipc_focus_pane` (`src/window/ipc_handlers.rs`), que prennent aussi Cmd+P, Cmd+J, le clic sur une notif, la palette de recherche et le dialogue de doublon. Pour trouver l'auteur : regarder la ligne `performKeyEquivalent` juste avant (un Cmd+P = Mickael), puis chercher dans les transcripts `~/.claude/projects/**/*.jsonl` les `new-tab`, `close-tab`, `split` ou `focus-pane` envoyés au même moment. Le 14/10/2026, c'était une session qui testait Kova Float en ouvrant et fermant des onglets dans le Kova de Mickael. Les lignes du log ne portent que l'heure, sans la date : filtrer par numéro de ligne à partir d'un repère connu, pas par heure.

## Tests

- **Lancer les tests automatisés après chaque modification de code.** Dès qu'une modif touche le code Rust, exécuter `cargo test` (le target est global, pas besoin de `build.sh` pour ça) et vérifier que tout est vert avant de considérer la modif terminée. Un test rouge fait partie du diff : le corriger, ne pas le laisser de côté.
- **Écrire un TU quand on ajoute/modifie de la logique pure et testable** (formatage, calcul de layout/géométrie, hit-test, parsing, machine à états). Ajouter un `#[test]` inline qui la couvre, dans un `#[cfg(test)] mod tests` du même fichier. Ne pas chercher à tester le rendu Metal ni l'UI AppKit (effets de bord GPU/fenêtre) : isoler la logique pure et la tester elle.
- Ne jamais lancer l'application (open, Kova.app, etc.) — laisser l'utilisateur tester manuellement.
- **Capturer une fenêtre de Kova** (pour mesurer un correctif visuel) : `screencapture -x -o -l <window id>` demande le numéro de fenêtre CoreGraphics, que rien dans Kova ne rapporte. L'obtenir depuis le pid en quelques lignes de Swift : `CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID)`, garder les entrées dont le `kCGWindowOwnerPID` est le pid et le `kCGWindowLayer` vaut 0. Un process Kova possède plusieurs fenêtres en layer 0 (bandes fines, une petite icône) : la principale est la plus grande, donc capturer chacune et garder celle qui a la taille complète de la fenêtre.
- **Une instance de test (le binaire de build lancé à côté du Kova de Mickael, quand il l'a autorisé) s'annonce avant de partir, par une carte** : `kova ask "…" --actions "OK,Plus tard"` (ou `kfloat ask` tant que son Kova ne connaît pas `ask`), et on attend son OK. Sa fenêtre passe devant au lancement ; vue arriver en plein travail, il la ferme. Lancer avec un environnement propre (`env -i HOME USER SHELL PATH…`) : héritées de la session Claude qui lance, les variables `CLAUDE_CODE_*` font croire aux Claude des panes qu'ils sont des sous-sessions, sans registre ni transcript. Et un `KOVA_ASK_DIR` à part, pour ne pas toucher aux questions du vrai Kova. Né le 14/10/2026 pendant le portage de `kova ask` ; ses mots : « préviens moi parce que qd je vois la fenetre arrivée alors que je travaille je la ferme, maintenant qu'on a un moyen de communiquer pendant que kova est pas focus, utilise-le ».

## Principes

- Mac-only, pas de cross-platform
- Performance et RAM minimale avant tout
- Pas de feature creep côté app : tabs, splits, config, c'est tout. Deux extensions admises : Kova sert aussi de bibliothèque de terminal à Kana (levée par Mickael le 13/10/2026, chantier décrit dans `docs/embedding.md`), et Kova affiche les questions des agents (`kova ask`, levée le 14/10/2026 : « la règle je m'en fous » ; `src/ask.rs`, `src/ask_card.rs`, `docs/ipc.md` § `ask`), portées depuis Kova Float.
- **Le comportement que Mickael a validé (« ça me convient », « c'est bon ») ne change plus ; le code, lui, peut bouger, à condition que des tests prouvent que le comportement est identique.** Ordre imposé : les tests qui figent le comportement d'abord, verts, puis le déplacement. Si une revue trouve un écart entre le code et les specs, ce sont les specs qu'on aligne sur le code, jamais l'inverse : changer un comportement validé introduit des régressions sur quelque chose qu'il a déjà accepté. (Règle reformulée le 13/10/2026 ; avant, le code validé lui-même ne se modifiait plus.)

## Le skill `kova` est la surface publique de cet outil

`~/.claude/skills/kova/SKILL.md` — le vrai fichier est
`~/AI directory/claude-config/skills/kova/SKILL.md`, suivi par git comme le reste de la conf
Claude ; `~/.claude/skills` n'est qu'un symlink vers ce dossier — décrit comment une session,
depuis n'importe où sur ce Mac, se sert de kova : les
commandes, les chemins, les ports, ce qu'elle n'a pas le droit de faire. Rien ne le synchronise
automatiquement.

**Un changement ici qui touche ce que le skill promet se répercute dans le skill dans la foulée** :
une commande ou un flag, un chemin de socket ou de données, un port, une valeur par défaut, un nom
de fichier de conf, une règle sur ce qu'une session peut toucher. Un skill périmé est pire que pas
de skill du tout, parce qu'une session agit sur ce qu'il dit. `/skill-check kova` compare les deux
et signale ce qui a divergé.
