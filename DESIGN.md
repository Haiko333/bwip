# bwip : système de design « Console »

Direction retenue le 2026-12-19 (maquette : `design-lab/console/index.html`, non versionnée).

**Idée : le web *est* une TUI.** La TUI ratatui et la page de `bwip web` partagent la même grille, les mêmes panneaux, les mêmes palettes et les mêmes raccourcis clavier. Quelqu'un qui connaît l'une se repère tout de suite dans l'autre.

## 1. Principes

1. **Une grille de caractères.** Tout est mono. Les panneaux sont des cadres fins, avec leur titre posé *dans* le cadre (`┌─ ↓ téléchargement ─┐`). Pas de carte flottante, pas d'ombre, pas de dégradé.
2. **Les couleurs ont un sens, et un seul.** Vert = téléchargement, magenta = envoi, ambre = latence, rouge = problème. Aucune couleur décorative.
3. **Dense et lisible d'un coup d'œil.** Les chiffres clés sont gros (`412,6`). Tout le reste est en 13 px, en minuscules, avec des libellés courts.
4. **Le diagnostic se dit en phrase.** Chaque test se termine par une « lecture » en français simple (« Rapide, mais la latence s'envole sous charge »), puis l'explication et le correctif possible.
5. **Clavier d'abord.** Chaque action a sa touche, affichée sur le bouton (`R relancer`). Les mêmes touches marchent dans la TUI et dans le web.

## 2. Couleurs : trois palettes (touche `C`)

`auto` suit le système : Craie en clair, Nuit en sombre. `C` fait défiler auto → craie → nuit → ambre, et le choix est mémorisé (`~/.bwip/config.json` pour la TUI, `localStorage` pour le web).

| Jeton | Craie | Nuit | Ambre |
|---|---|---|---|
| `bg` | `oklch(0.975 0.006 250)` `#f4f7fb` | `oklch(0.17 0.02 265)` `#0b0f18` | `oklch(0.16 0.015 60)` `#120c07` |
| `panel` | `oklch(0.995 0.003 250)` `#fcfeff` | `oklch(0.2 0.025 265)` `#101622` | `oklch(0.19 0.02 60)` `#1b120b` |
| `line` | `oklch(0.82 0.02 255)` `#bcc5d1` | `oklch(0.36 0.03 265)` `#353d4d` | `oklch(0.38 0.06 65)` `#583b1d` |
| `ink` | `oklch(0.25 0.04 265)` `#182135` | `oklch(0.92 0.015 250)` `#dde6ee` | `oklch(0.85 0.14 75)` `#ffc05a` |
| `muted` | `oklch(0.5 0.03 260)` `#596475` | `oklch(0.7 0.025 255)` `#94a0ae` | `oklch(0.66 0.09 70)` `#b68852` |
| `down` | `oklch(0.55 0.16 155)` `#008b45` | `oklch(0.78 0.15 155)` `#59d38c` | `oklch(0.85 0.14 75)` `#ffc05a` |
| `up` | `oklch(0.55 0.2 330)` `#ad36a7` | `oklch(0.75 0.17 335)` `#ee80d8` | `oklch(0.72 0.12 60)` `#db9152` |
| `lat` | `oklch(0.62 0.15 65)` `#c26f00` | `oklch(0.82 0.14 75)` `#f9b64f` | `oklch(0.92 0.09 90)` `#fce39f` |
| `bad` | `oklch(0.55 0.2 28)` `#cc2823` | `oklch(0.72 0.17 30)` `#fd7562` | `oklch(0.72 0.17 35)` `#fc7756` |

- `sel` / `sel-ink` (survol, sélection) = `ink` / `bg` inversés.
- Le web utilise l'OKLCH, la TUI l'hex en truecolor. Sur un terminal en 256 couleurs, ratatui prend la couleur la plus proche ; en 16 couleurs, la TUI retombe sur les couleurs ANSI (vert, magenta, jaune, rouge).
- Ambre est monochrome (phosphore) : le téléchargement et l'envoi s'y distinguent par la teinte et la forme, pas seulement par la couleur.
- Fond d'état : la couleur à 14 % d'opacité sur `panel` (web uniquement).

## 3. Typographie

- **Web** : Martian Mono variable, largeur 87,5 %, auto-hébergée (woff2, licence OFL), jamais via un CDN, puisque `bwip web` doit marcher hors ligne. Repli : `ui-monospace, "Cascadia Mono", monospace`.
- **TUI** : la police du terminal.

| Rôle | Taille web | Graisse |
|---|---|---|
| Chiffre clé (débit) | `clamp(40px, 5vw, 64px)`, interlettrage -0,03em | 800 |
| Chiffre secondaire (latence…) | 22 px | 800 |
| Lecture (phrase de diagnostic) | `clamp(16px, 1.6vw, 20px)` | 600 |
| Texte, valeurs, titres de panneau | 13 px | 400 / 600 |
| Touches, libellés d'unité | 12 px | 400, avec la lettre de la touche en 600 et en `down` |

Les chiffres sont tabulaires partout, au format français (`412,6`), avec l'unité séparée et en `muted`. Les libellés sont en minuscules dans les panneaux, sans capitales espacées.

## 4. Espacements, formes

- Échelle : 4, 8, 12, 16, 24, 32, 48 px (`--s1` à `--s7`). Espace entre panneaux : 12 px.
- Rayons : 4 px pour les panneaux, 3 px pour les touches, 2 px pour la pastille de note. Bordures : 1 px `line`. Aucune ombre.
- Mise en page web : grille de 12 colonnes, `max-width` 1480 px. Sous 1000 px, tous les panneaux passent en pleine largeur et la colonne des barres du traceroute est masquée.
- TUI : 80 × 24 minimum. Au-delà, les graphes s'élargissent ; la disposition ne change pas.

## 5. Composants (même nom dans la TUI et dans le web)

| Composant | Rôle | Web | TUI (ratatui) |
|---|---|---|---|
| `head` | Barre du haut : marque `▍bwip`, serveur, ligne, heure, état | flex qui passe à la ligne | `Paragraph` sur 1 ligne |
| `keys` | Raccourcis cliquables | `button.key`, 32 px de haut minimum | ligne du bas `R relancer  C palette…` |
| `box` | Panneau titré dans le cadre, avec une étiquette d'unité à droite | `section.box > h2`, `.tag` | `Block::bordered().title(..).title(Line::from(unit).right_aligned())` |
| `rate` | Gros chiffre, unité, pic et nombre de flux | `.rate` | `Paragraph`, avec les gros chiffres en option (`--big`) |
| `plot` | Aire ou ligne en matrice de points | **canvas** (`dotPlot`) | `Canvas` / `Chart` en `Marker::Braille` |
| `kv` | Liste clé → valeur du diagnostic | `dl.kv` | `Table` sans bordure |
| `grade` | Note de bufferbloat A+ à F | pastille `bad`, `ok` ou `lat` | `Span` avec un fond |
| `say` | Lecture du test en une phrase, puis l'explication | `.say` + `p` | `Paragraph` qui passe à la ligne |
| `hops` | Traceroute : n°, hôte, ms, barre `▮` | `ol.hops` | `List` |

**Graphes web : jamais de caractères braille dans le DOM.** Leur rendu dépend des polices installées : on a vu en capture des grilles grossières, et le caractère vide U+2800 affiché en points pâles. Le web dessine les points sur un canvas (pas de 5 px, rayon de 0,32 × le pas, points éteints à 12 %). Le grain reste le même que dans la TUI.

États à prévoir : au repos (aucun test, invitation `R lancer`), en cours (phase active dans `head`), terminé, erreur réseau (panneau `bad` qui dit quoi faire : « Cloudflare ne répond pas. Essaie `G` pour changer de serveur »), mode confidentialité (`P` remplace FAI, IP et lieu par `•••`).

## 6. Mouvement

- **Niveau 2 (expressif).** `prefers-reduced-motion` dans le web, `--no-anim` dans la TUI : on affiche l'état final, sans décryptage.
- **Moment signature : le test se dessine.** Les graphes se remplissent point par point en direct (le flux SSE dans le web, ticks de 50 ms dans la TUI). La latence est tracée sur toute la durée du test, ce qui rend le bufferbloat visible au moment où le téléchargement démarre. À la fin, les valeurs se **décryptent** de gauche à droite (700 ms, glyphes `0-9#%/<>*`).
- Changement de palette (`C`) : fondu des couleurs de 300 ms dans le web, instantané dans la TUI.
- Survol des touches : inversion `sel`/`sel-ink` en 140 ms. Appui : décalage de 1 px vers le bas.
- Courbe : `cubic-bezier(0.22, 1, 0.36, 1)`. Pas de rebond, et seules les propriétés `transform`, `opacity` et les couleurs sont animées.

## 7. Contenu

- Français par défaut, anglais via `--lang en` ou `LANG`. Une phrase, pas de jargon sans explication : « bufferbloat » est toujours suivi de ce qu'il cause.
- Aucune donnée inventée : un chiffre absent s'affiche `—`, jamais une valeur d'exemple.
