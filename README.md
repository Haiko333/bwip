# bwip

**Test de débit et diagnostic réseau, dans le terminal et dans le navigateur.**
*Speed test and network diagnostics for the terminal and the browser (Linux, macOS, Windows). Interface in French; English is planned.*

bwip ne s'arrête pas au débit. Il mesure ce qui fait vraiment ramer une visio ou une partie en ligne : la **latence quand la ligne est chargée** (bufferbloat), la perte de paquets, le DNS et le chemin jusqu'au serveur. Puis il le dit en une phrase.

```
▍bwip  Cloudflare CDG · FAI AS12322 · terminé en 8,6 s · 21:04
┌ ↓ téléchargement ───────── Mbit/s ┐┌ ↑ envoi ───────────────── Mbit/s ┐
│302,2 Mbit/s     pic 304,1 · 6 flux││90,8 Mbit/s      pic 128,0 · 4 flux│
│⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿││      ⣶⣤⣀⣀⣀⣸⣿⣿⣇⣀⣀⣰⣾⣿⣿⣷⣀⣀⣶⣿⣿⣿⣶⣶⣀⣀│
└───────────────────────────────────┘└──────────────────────────────────┘
┌ latence pendant tout le test ─ ms ┐┌ diagnostic ──────────────────────┐
│repos 10 ms   sous charge 92 ms    ││bufferbloat  C  +81 ms            │
│              ⢀⡠⠄ ⠤ ⠤⣀⡀⠠⠄ ⠒⣀ ⢀⣀⡀⠠⠤ ││perte       0,0 % sur 50          │
│⠤⠔⠢⠔⠒⠤⠤⠤⠔⠢⠤⠤⠤                     ││dns 17 ms · mtu 1500 · 7 sauts    │
└───────────────────────────────────┘└──────────────────────────────────┘
┌ lecture ──────────────────────────────────────────────────────────────┐
│Rapide, mais la latence s’envole sous charge                           │
│La ligne tient la 4K et la visio sans problème. Mais quand elle est    │
│chargée, la latence passe de 10 à 92 ms : un appel ou une partie en    │
│ligne rame pendant un gros téléchargement. C’est du bufferbloat,       │
│souvent réglable sur la box (SQM ou QoS).                              │
└───────────────────────────────────────────────────────────────────────┘
 R relancer  C palette : auto  P privé : non  H historique  T chemin  Q quitter
```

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

Binaires pour Linux (x86_64, arm64), macOS (Apple Silicon, Intel) et Windows sur la page [Releases](https://github.com/Haiko333/bwip/releases).

Avec Rust :

```sh
cargo install --git https://github.com/Haiko333/bwip bwip
```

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
