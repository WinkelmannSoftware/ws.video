#!/usr/bin/env bash
# whisper-rs-sys 0.15 ist für Windows nur mit MSVC gedacht. Für MSYS2 (gcc) zwei kleine Anpassungen im
# heruntergeladenen Quelltext (nach `cargo fetch`, vor `cargo build`):
#  1. die MSVC-Option /utf-8 nur bei MSVC setzen
#  2. ggml-Bibliotheken unter MinGW mit dem üblichen Vorsatz „lib“ (libggml.a), sonst findet rustc sie nicht
# Dazu beim Bauen WHISPER_DONT_GENERATE_BINDINGS=1 setzen (mitgelieferte Bindungen, Aufzählungen als u32).
set -euo pipefail
gefunden=0
for d in "$(cygpath -u "$USERPROFILE")"/.cargo/registry/src/*/whisper-rs-sys-0.15.*; do
  [ -d "$d" ] || continue
  gefunden=1
  sed -i 's|config.cxxflag("/utf-8");|if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") { config.cxxflag("/utf-8"); }|' "$d/build.rs"
  sed -i 's|^if (WIN32)$|if (WIN32 AND NOT MINGW)|' "$d/whisper.cpp/ggml/CMakeLists.txt"
  grep -n 'utf-8' "$d/build.rs"; grep -n 'WIN32 AND NOT MINGW' "$d/whisper.cpp/ggml/CMakeLists.txt"
done
[ $gefunden = 1 ] || { echo "whisper-rs-sys nicht gefunden"; exit 1; }
