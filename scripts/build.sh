#!/usr/bin/env bash
# Construit une version opérationnelle de Surveo (IMPL.md, « Ordre de
# réalisation (phase 4) ») : les interfaces, puis l'agent et la console
# (relais intégré) pour Linux et pour Windows, compilés depuis Linux.
#
# Résultat dans dist/ : surveo-<version>-linux.tar.gz et
# surveo-<version>-windows.zip, avec leurs empreintes SHA-256. Chaque
# archive porte aussi, dans mises-a-jour/, l'agent et la console de cette
# version pour chaque système, signés par la clé du projet : la console
# qui porte le relais les propose aux postes et aux consoles jointes plus
# anciens (SPEC.md, 7.6 ; IMPL.md, 7.5 et 7.7).
#
# La clé du projet est lue dans $SURVEO_CLE_PROJET, par défaut
# ~/.config/surveo/cle-projet.json ; elle ne doit jamais entrer dans le
# dépôt. Sans elle, les archives sont faites sans mises à jour.
#
# Usage : scripts/build.sh [--linux-seul]
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
WIN=x86_64-pc-windows-gnu
KEY=${SURVEO_CLE_PROJET:-$HOME/.config/surveo/cle-projet.json}

echo "== Interfaces"
(cd ui && npm ci --no-audit --no-fund --silent && npm run --silent build)

echo "== Linux"
cargo build --release -p surveo-agent -p surveo-console -p surveo-identity --bin surveo-agent --bin surveo-console --bin surveo-signer
if [[ "${1:-}" != "--linux-seul" ]]; then
  echo "== Windows"
  cargo build --release --target "$WIN" -p surveo-agent -p surveo-console
fi

rm -rf dist && mkdir -p dist

# Agents et consoles signés, livrés avec la console (MAJ-1, MAJ-2, MAJ-9).
UPDATES=dist/mises-a-jour
if [[ -f "$KEY" ]]; then
  echo "== Mises à jour signées"
  mkdir -p "$UPDATES"
  sign() { # $1 = agent|console, $2 = plateforme, $3 = programme, $4 = nom livré
    cp "$3" "$UPDATES/$4"
    target/release/surveo-signer signer "$KEY" "$1" "$2" "$VERSION" "$UPDATES/$4" > /dev/null
    target/release/surveo-signer verifier "$UPDATES/$4.maj"
  }
  for p in agent console; do
    sign $p linux-x86_64 target/release/surveo-$p "surveo-$p-$VERSION-linux-x86_64"
    if [[ "${1:-}" != "--linux-seul" ]]; then
      sign $p windows-x86_64 target/$WIN/release/surveo-$p.exe "surveo-$p-$VERSION-windows-x86_64.exe"
    fi
  done
else
  echo "!! Clé du projet introuvable ($KEY) : archives sans mises à jour" >&2
fi

assemble() { # $1 = système, puis les fichiers à livrer
  local os=$1; shift
  local dir="dist/surveo-$VERSION-$os"
  mkdir -p "$dir"
  cp "$@" "$dir/"
  if [[ -d "$UPDATES" ]]; then cp -r "$UPDATES" "$dir/"; fi
  sed "s/{VERSION}/$VERSION/" scripts/LISEZMOI.txt > "$dir/LISEZMOI.txt"
  (cd "$dir" && find . -type f ! -name SHA256SUMS -printf '%P\n' | sort | xargs sha256sum -- > SHA256SUMS)
}

assemble linux target/release/surveo-agent target/release/surveo-console
tar -C dist -czf "dist/surveo-$VERSION-linux.tar.gz" "surveo-$VERSION-linux"

if [[ "${1:-}" != "--linux-seul" ]]; then
  assemble windows target/$WIN/release/surveo-agent.exe target/$WIN/release/surveo-console.exe \
    target/$WIN/release/WebView2Loader.dll
  (cd dist && rm -f "surveo-$VERSION-windows.zip" && zip -qr "surveo-$VERSION-windows.zip" "surveo-$VERSION-windows")
fi

rm -rf "$UPDATES"
(cd dist && sha256sum -- *.tar.gz *.zip 2>/dev/null > SHA256SUMS || true)
ls -l dist
