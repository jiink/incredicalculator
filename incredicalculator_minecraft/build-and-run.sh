#!/usr/bin/env bash
# Builds the calculator core (WebAssembly) and the Paper plugin, then starts a
# local Paper server in ./run with the plugin installed. Connect from
# Minecraft to "localhost" (WSL forwards the port to Windows).
#
#   ./build-and-run.sh           build, then start the server
#   ./build-and-run.sh --build   build only; the jar is plugin/build/libs/
#
# Needs Java 25 or newer: JAVA_HOME, a JDK unpacked in ~/.local/opt/jdk-25*,
# or `java` on PATH.
set -euo pipefail

MC_VERSION="26.3"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$HERE")"
RUN="$HERE/run"

if [[ -z "${JAVA_HOME:-}" ]]; then
    for jdk in "$HOME"/.local/opt/jdk-25*; do
        [[ -x "$jdk/bin/java" ]] && export JAVA_HOME="$jdk"
    done
fi
if [[ -n "${JAVA_HOME:-}" ]]; then
    export PATH="$JAVA_HOME/bin:$PATH"
fi
command -v java >/dev/null || { echo "Java 25+ not found; set JAVA_HOME." >&2; exit 1; }

echo "== Building the core"
rustup target list --installed | grep -qx wasm32-unknown-unknown \
    || rustup target add wasm32-unknown-unknown
(cd "$ROOT" && cargo build --release --target wasm32-unknown-unknown \
    --manifest-path incredicalculator_minecraft/Cargo.toml)

echo "== Building the plugin"
(cd "$HERE/plugin" && ./gradlew build --quiet)
JAR="$(ls "$HERE"/plugin/build/libs/incredicalculator-minecraft-*.jar | head -n 1)"
echo "Built $JAR"

[[ "${1:-}" == "--build" ]] && exit 0

mkdir -p "$RUN/plugins"
cd "$RUN"

if [[ ! -f paper.jar ]]; then
    echo "== Downloading Paper $MC_VERSION"
    URL="$(curl -fsS "https://fill.papermc.io/v3/projects/paper/versions/$MC_VERSION/builds" \
        | python3 -c 'import json, sys
builds = [b for b in json.load(sys.stdin) if b["channel"] == "STABLE"]
print(builds[0]["downloads"]["server:default"]["url"])')"
    curl -fL -o paper.jar.part "$URL"
    mv paper.jar.part paper.jar
fi

if ! grep -qs '^eula=true' eula.txt; then
    echo "The Minecraft server needs you to accept the EULA: https://aka.ms/MinecraftEULA"
    read -r -p "Accept it? [y/N] " answer
    [[ "$answer" =~ ^[Yy] ]] || exit 1
    echo "eula=true" > eula.txt
fi

if [[ ! -f server.properties ]]; then
    # A flat creative world with room to build, written once; edit freely.
    cat > server.properties <<'EOF'
motd=Incredicalculator dev server
level-name=world
level-type=minecraft\:flat
gamemode=creative
difficulty=peaceful
spawn-monsters=false
spawn-protection=0
view-distance=10
simulation-distance=10
EOF
fi

rm -f plugins/incredicalculator-minecraft-*.jar
cp "$JAR" plugins/

echo "== Starting Paper (type 'op <your name>' here, then /calc spawn in game)"
exec java -Xms1G -Xmx2G -jar paper.jar --nogui
