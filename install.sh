#!/bin/sh
# Installe bwip depuis les releases GitHub (Linux, macOS).
#   curl -fsSL https://raw.githubusercontent.com/Haiko333/bwip/main/install.sh | sh
# Variables : BWIP_VERSION (ex. v0.1.1, sinon la dernière), BWIP_INSTALL_DIR (sinon ~/.local/bin).
set -eu

repo="Haiko333/bwip"
dir="${BWIP_INSTALL_DIR:-$HOME/.local/bin}"

fail() { echo "bwip : $*" >&2; exit 1; }
command -v curl >/dev/null || fail "curl est requis."
command -v tar >/dev/null || fail "tar est requis."

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64 | Linux-amd64) target="x86_64-unknown-linux-musl" ;;
    Linux-aarch64 | Linux-arm64) target="aarch64-unknown-linux-musl" ;;
    Darwin-arm64) target="aarch64-apple-darwin" ;;
    Darwin-x86_64) target="x86_64-apple-darwin" ;;
    *) fail "système non pris en charge : $(uname -s) $(uname -m). Essaie : cargo install bwip" ;;
esac

version="${BWIP_VERSION:-}"
if [ -z "$version" ]; then
    # /releases/latest redirige vers /releases/tag/<version>.
    url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest")
    version="${url##*/}"
fi
case "$version" in v*) ;; *) fail "version introuvable (réponse : $version)." ;; esac

name="bwip-$version-$target"
base="https://github.com/$repo/releases/download/$version"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "bwip $version ($target)"
curl -fsSL -o "$tmp/$name.tar.gz" "$base/$name.tar.gz" || fail "téléchargement impossible : $base/$name.tar.gz"
curl -fsSL -o "$tmp/$name.tar.gz.sha256" "$base/$name.tar.gz.sha256" || fail "empreinte introuvable."

expected=$(cut -d ' ' -f 1 "$tmp/$name.tar.gz.sha256")
if command -v sha256sum >/dev/null; then
    actual=$(sha256sum "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
else
    actual=$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d ' ' -f 1)
fi
[ "$expected" = "$actual" ] || fail "empreinte SHA-256 incorrecte, archive rejetée."

tar xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dir"
# mv d'un fichier temporaire : remplace sans casser un bwip en cours d'exécution.
cp "$tmp/$name/bwip" "$dir/.bwip.new"
chmod 755 "$dir/.bwip.new"
mv -f "$dir/.bwip.new" "$dir/bwip"
echo "installé : $dir/bwip"

case ":$PATH:" in
    *":$dir:"*) echo "lance : bwip" ;;
    *) echo "ajoute $dir à ton PATH, par exemple : echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile" ;;
esac
