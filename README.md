# bwip

**Test de débit et diagnostic réseau, dans le terminal et dans le navigateur.**
*Speed test and network diagnostics for the terminal and the browser (Linux, macOS, Windows). Interface in French; English is planned.*

bwip ne s'arrête pas au débit. Il mesure ce qui fait vraiment ramer une visio ou une partie en ligne : la **latence quand la ligne est chargée** (bufferbloat), la perte de paquets, le DNS et le chemin jusqu'au serveur. Puis il le dit en une phrase.

![bwip dans le terminal : débit, latence sous charge, diagnostic, chemin et palettes](docs/demo.gif)

## Ce que mesure bwip

| Mesure | Comment |
|---|---|
| Débit descendant et montant | 6 et 4 flux HTTPS en parallèle vers Cloudflare, en ignorant la montée en charge de TCP. L'envoi n'est compté qu'une fois confirmé par le serveur. |
| Latence au repos et **sous charge** | Sondes HTTP pendant tout le test, en retirant le temps de traitement du serveur (`Server-Timing`). La hausse sous charge donne la note de bufferbloat, de A+ à F. |
| Gigue | Écart moyen entre deux mesures de latence successives. |
| DNS | Résolution d'un nom jamais demandé, donc sans cache, par le résolveur du système. |
| Perte de paquets | 50 échos ICMP. |
| Chemin (traceroute) | Sondes ICMP à TTL croissant. |
| MTU du chemin | Échos ICMP avec « ne pas fragmenter », recherche dichotomique entre 576 et 1500 octets. |
| Connexion | FAI, ASN, point de présence Cloudflare, TLS, interface réseau, VPN probable. |

Les sondes ICMP fonctionnent **sans droits administrateur** : socket ICMP « datagramme » sous Linux et macOS, API `IcmpSendEcho` sous Windows. Si ton Linux refuse le ping sans droits, bwip le dit et explique pourquoi (`sysctl net.ipv4.ping_group_range`).

## Installation

**Linux et macOS**

```sh
curl -fsSL https://raw.githubusercontent.com/Haiko333/bwip/main/install.sh | sh
```

Le script installe `bwip` dans `~/.local/bin` (ou dans `BWIP_INSTALL_DIR`). Il vérifie l'empreinte SHA-256 de l'archive. Le binaire Linux est statique et tourne sur toute distribution, sur x86_64 comme sur arm64.

**Windows** (PowerShell)

```powershell
irm https://raw.githubusercontent.com/Haiko333/bwip/main/install.ps1 | iex
```

Le script installe `bwip.exe` dans `%LOCALAPPDATA%\Programs\bwip` et l'ajoute au PATH. Lance bwip dans Windows Terminal : l'ancienne console affiche mal les graphes.

Relancer le script met bwip à jour. `BWIP_VERSION=v0.1.1` installe une version précise.

**Avec Rust**

```sh
cargo install bwip
```

**À la main** : télécharge l'archive de ton système sur la page [Releases](https://github.com/Haiko333/bwip/releases), puis décompresse-la.

- **macOS** : le binaire n'est pas signé. Après un téléchargement par le navigateur, autorise-le avec `xattr -d com.apple.quarantine ./bwip`. Le script d'installation n'a pas ce problème.
- **Windows** : SmartScreen peut avertir au premier lancement : « Informations complémentaires » puis « Exécuter quand même ».

## Utilisation

```sh
bwip                  # interface terminal
bwip web              # interface web locale (ouvre http://127.0.0.1:7878/?t=…)
bwip --cli            # texte simple
bwip --json           # rapport complet en JSON
bwip --csv            # une ligne CSV (en-tête compris)
bwip --history        # derniers tests enregistrés
```

| Option | Effet |
|---|---|
| `--max-mb 50` | Volume maximal par sens, en Mo (50 par défaut). |
| `--seconds 8` | Durée maximale de chaque sens. |
| `-4`, `--ipv4` | Force l'IPv4. |
| `--no-diag` | Sans perte, chemin ni MTU. |
| `--privacy` | Masque IP, FAI, ville et routeurs, partout (écran, JSON, CSV). |
| `--palette craie\|nuit\|ambre` | Palette de couleurs (par défaut : `auto`, qui suit le terminal ou le système). |
| `--no-save` | N'enregistre pas le test. |
| `--no-anim` | Sans animation. |
| `--server URL` | Autre serveur compatible avec l'API de speed.cloudflare.com. |

Touches (terminal et web) : **R** relancer, **C** palette, **P** confidentialité, **H** historique, **T** chemin, **Q** quitter (terminal), **J** copier le JSON (web).

### Limite de Cloudflare

Le serveur public de Cloudflare limite le volume par adresse IP : environ 250 Mo par heure d'après nos essais. Au-delà, il refuse les gros téléchargements pendant une heure (réponse 429) et l'envoi se fige. bwip affiche alors combien de temps attendre. C'est pourquoi chaque sens est plafonné à 50 Mo par défaut. Sur une ligne très rapide (plus de 500 Mbit/s), monte `--max-mb` pour mesurer plus longtemps, en sachant que le quota s'épuisera plus vite.

## Données et confidentialité

- L'historique est dans `~/.bwip/history.db` (SQLite) et les préférences dans `~/.bwip/config.json`. Rien n'est envoyé ailleurs qu'au serveur de test.
- `bwip web` n'écoute que sur `127.0.0.1`. Il refuse les requêtes venues d'un autre site ou d'un nom d'hôte non local (protection contre le rattachement DNS). L'API exige en plus un jeton tiré à chaque lancement, qui figure dans l'adresse ouverte (`?t=…`).
- `~/.bwip` n'est lisible que par son propriétaire. En mode confidentialité, l'historique est enregistré sans IP, FAI, ville, résolveur ni routeurs.
- Un test incomplet (sans débit descendant) n'est pas enregistré, et `bwip --cli/--json/--csv` sort alors avec le code 1.

## Développement

```sh
cargo test --workspace                     # n'appelle jamais Internet : faux serveur local
cargo run -p bwip-net --example probe      # sondes ICMP en direct vers 1.1.1.1
cargo run -p bwip-core --example run       # test réel, événements en JSON
```

- `crates/bwip-net` : sondes ICMP sans privilège (code propre à chaque OS).
- `crates/bwip-core` : mesures et verdict, sans interface. Publie des événements au fil de l'eau.
- `crates/bwip` : CLI, historique, TUI (ratatui) et serveur web (axum, page embarquée dans le binaire).
- `DESIGN.md` : le système visuel « Console », commun au terminal et au web.

## Licence

MIT. La police Martian Mono (Evil Martians) est sous licence SIL OFL 1.1 : voir `crates/bwip/web/fonts/OFL.txt`.
