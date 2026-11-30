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
# Chaque archive porte aussi, dans module-vigilance/, le module de
# détection de harcèlement et de détresse (SPEC.md, SENS-13 ; IMPL.md,
# 5.3) : le modèle, ONNX Runtime de chaque système et le runtime Visual
# C++ pour Windows, signés par la clé du projet. Ses fichiers sources ne
# sont pas dans le dépôt : ils sont lus dans $SURVEO_MODULE, par défaut
# ~/.local/share/surveo-build/module-vigilance (IMPL.md, 5.3, « Module »).
#
# La clé du projet est lue dans $SURVEO_CLE_PROJET, par défaut
# ~/.config/surveo/cle-projet.json ; elle ne doit jamais entrer dans le
# dépôt. Sans elle, les archives sont faites sans mises à jour ni module.
#
# Usage : scripts/build.sh [--linux-seul]
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
WIN=x86_64-pc-windows-gnu
KEY=${SURVEO_CLE_PROJET:-$HOME/.config/surveo/cle-projet.json}
MODULE_SRC=${SURVEO_MODULE:-$HOME/.local/share/surveo-build/module-vigilance}
# Version du modèle : elle ne change qu'avec le modèle, et un poste qui a
# déjà le module ne retire que les fichiers changés.
MODULE_VERSION=1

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

# Module de vigilance, signé, livré avec la console (SENS-13).
MODULE=dist/module-vigilance
if [[ -f "$KEY" && -d "$MODULE_SRC" ]]; then
  echo "== Module de vigilance"
  mkdir -p "$MODULE"
  cp -r "$MODULE_SRC"/. "$MODULE"/
  rm -f "$MODULE/module.maj"
  target/release/surveo-signer module "$KEY" "$MODULE_VERSION" "$MODULE" > /dev/null
  target/release/surveo-signer verifier-module "$MODULE"
else
  echo "!! Module de vigilance absent ($MODULE_SRC) ou clé du projet introuvable : archives sans module" >&2
fi

assemble() { # $1 = système, puis les fichiers à livrer
  local os=$1; shift
  local dir="dist/surveo-$VERSION-$os"
  mkdir -p "$dir"
  cp "$@" "$dir/"
  if [[ -d "$UPDATES" ]]; then cp -r "$UPDATES" "$dir/"; fi
  if [[ -d "$MODULE" ]]; then cp -r "$MODULE" "$dir/"; fi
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

rm -rf "$UPDATES" "$MODULE"
(cd dist && sha256sum -- *.tar.gz *.zip 2>/dev/null > SHA256SUMS || true)
ls -l dist
