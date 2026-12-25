#!/usr/bin/env bash
# Plays cards in Forge and writes down how each ends: run.sh CARDS.txt TRIES cast|die|use|round > forge.out
# CARDS.txt has a card's name on each line. Gets Forge and Java from nixpkgs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); cards=$(realpath "$1"); tries=${2:-6}; mode=${3:-cast}
forge=$(nix build --no-link --print-out-paths nixpkgs#forge-mtg)/share/forge
java=$(nix build --no-link --print-out-paths nixpkgs#jdk17)/bin
jar=$(ls "$forge"/forge-gui-desktop*.jar)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
"$java/javac" -nowarn -d "$work" -cp "$jar" "$here/Duel.java"
opens=(); for p in java.base/java.lang java.base/java.util java.base/java.text java.desktop/java.awt.font; do opens+=(--add-opens "$p=ALL-UNNAMED"); done
cd "$forge" && HOME=$work "$java/java" -Xmx4g -Duser.home="$work" "${opens[@]}" -cp "$work:$jar" Duel "$here/board.txt" "$cards" "$tries" "$mode"
