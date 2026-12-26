#!/usr/bin/env bash
# Package the browser editor demo for https://reshiki.com/demo/ as a
# reshiki-web-demo.tar.gz holding one demo/ folder: examples/demo.html as its
# page, demo.webmanifest and app icons, demo-sw.js for offline use, the
# JavaScript it imports, the editor's WebAssembly and the license texts, all
# linked by relative paths. Run scripts/build_wasm.sh first, or pass --build to
# run it here. The archive goes to dist/reshiki-web-demo.tar.gz unless a path
# is given. --previous ARCHIVE keeps the files that archive's page loads, so a
# page cached before this release can still load its own files.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
package=$root/packages/editor

previous=
while [[ $# -gt 0 ]]; do
  case $1 in
    --build) "$root/scripts/build_wasm.sh"; shift ;;
    --previous) previous=$(cd "$(dirname "$2")" && pwd)/$(basename "$2"); shift 2 ;;
    *) break ;;
  esac
done
output=${1:-$root/dist/reshiki-web-demo.tar.gz}
mkdir -p "$(dirname "$output")"
output=$(cd "$(dirname "$output")" && pwd)/$(basename "$output")

for file in dist/editor/reshiki.js dist/editor/reshiki_bg.wasm dist/worker/reshiki_web_worker.js \
  dist/worker/reshiki_web_worker_bg.wasm dist/licenses; do
  if [[ ! -e $package/$file ]]; then
    echo "Missing packages/editor/$file: run scripts/build_wasm.sh first" >&2
    exit 1
  fi
done
for file in examples/demo.html examples/demo.webmanifest examples/demo-sw.js examples/demo-examples.js; do
  if [[ ! -f $package/$file ]]; then
    echo "Missing packages/editor/$file" >&2
    exit 1
  fi
done

icon_512=$root/assets/branding/exports/light/icon-512.png
icon_192=$root/assets/branding/exports/light/icon-192.png
for icon in "$icon_192" "$icon_512"; do
  if [[ ! -f $icon ]]; then
    echo "Missing branding icon: $icon" >&2
    exit 1
  fi
done

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
demo=$stage/demo
mkdir -p "$demo/src" "$demo/dist/editor" "$demo/dist/worker" "$demo/samples"

# The demo page sits one folder below src/ and dist/ in the package and beside
# them in the demo. It shows a download progress bar, so it is told the
# WebAssembly's size; a compressed response's Content-Length is smaller.
size=$(wc -c < "$package/dist/editor/reshiki_bg.wasm" | tr -d ' ')
SIZE=$size perl -pe 's#"\.\./(src|dist)/#"./$1/#g; s#"\./demo-examples\.js"#"./src/demo-examples.js"#; s/data-bytes="0"/data-bytes="$ENV{SIZE}"/' \
  "$package/examples/demo.html" > "$demo/index.html"
if grep -q '"\.\./' "$demo/index.html" || ! grep -q "data-bytes=\"$size\"" "$demo/index.html"; then
  echo "packages/editor/examples/demo.html no longer links ../src/ and ../dist/ as expected" >&2
  exit 1
fi
if ! grep -qF 'href="./demo.webmanifest"' "$demo/index.html" \
  || ! grep -qE 'register\(["'\'']\./demo-sw\.js["'\''],[[:space:]]*\{[[:space:]]*scope:[[:space:]]*["'\'']\./["'\''][[:space:]]*\}\)' "$demo/index.html"; then
  echo "packages/editor/examples/demo.html must link ./demo.webmanifest and register ./demo-sw.js at ./" >&2
  exit 1
fi
cp "$package/examples/demo.webmanifest" "$demo/demo.webmanifest"
cp "$package/examples/demo-examples.js" "$demo/src/"
# Ship the gallery's original drawings, including their layout and stereochemistry.
for sample in aspirin l-tryptophan caffeine beta-d-glucose estradiol 18-crown-6 diels-alder; do
  cp "$root/website/public/examples/$sample.rsk" "$demo/samples/"
done
cp "$icon_192" "$demo/icon-192.png"
cp "$icon_512" "$demo/icon-512.png"
# release.yml compares this with the published demo's.
awk -F '"' '/^version = / { print $2; exit }' "$root/Cargo.toml" > "$demo/VERSION"
cp "$package/src/editor.js" "$package/src/fonts.js" "$package/src/initialization.js" \
  "$package/src/xtb.js" "$package/src/worker.js" "$package/src/worker-handler.js" "$demo/src/"
cp "$package/dist/editor/reshiki.js" "$package/dist/editor/reshiki_bg.wasm" "$demo/dist/editor/"
# The service worker caches these modules after the editor starts.
cp "$package/dist/worker/reshiki_web_worker.js" "$package/dist/worker/reshiki_web_worker_bg.wasm" \
  "$demo/dist/worker/"
cp -R "$package/dist/licenses" "$demo/licenses"

# Name the modules and the WebAssembly by a hash of their content and point the
# files that load them at the new names. A release then changes every name, so
# a browser never pairs new JavaScript with old WebAssembly, and the files can
# be cached for as long as the host allows. Dependencies go first, so each hash
# covers the names the file loads. index.html keeps its name.
hashed() {
  local file=$demo/$1 name=${1##*/} hash new
  hash=$(shasum -a 256 "$file" | cut -c1-12)
  new=${name%.*}.$hash.${name##*.}
  mv "$file" "${file%/*}/$new"
  NAME=$name NEW=$new perl -pi -e 's/(?<![\w.-])\Q$ENV{NAME}\E(?![\w-])/$ENV{NEW}/g' \
    "$demo/index.html" "$demo"/src/*.js "$demo"/dist/editor/*.js "$demo"/dist/worker/*.js
  if ! grep -qrF "$new" "$demo/index.html" "$demo/src" "$demo/dist/editor" "$demo/dist/worker"; then
    echo "No demo file loads $1 any more" >&2
    exit 1
  fi
}
hashed dist/editor/reshiki_bg.wasm
hashed dist/worker/reshiki_web_worker_bg.wasm
hashed dist/worker/reshiki_web_worker.js
hashed src/worker-handler.js
hashed src/worker.js
hashed dist/editor/reshiki.js
hashed src/fonts.js
hashed src/initialization.js
hashed src/xtb.js
hashed src/editor.js
hashed src/demo-examples.js

# These files start the editor. The worker downloads on first use, or when the
# visitor keeps all tools offline. The editor requests CJK fonts on demand.
# Estimate transfer with deterministic gzip -9, after hashing rewrites imports.
# The host may choose another encoding, so the page labels this an estimate.
gzip_bytes() {
  local file total=0
  for file in "$@"; do
    total=$((total + $(gzip -9nc "$file" | wc -c)))
  done
  echo "$total"
}
estimate=$(gzip_bytes "$demo"/src/editor.*.js "$demo"/src/fonts.*.js "$demo"/src/initialization.*.js \
  "$demo"/src/xtb.*.js "$demo"/dist/editor/reshiki.*.js "$demo"/dist/editor/reshiki_bg.*.wasm)
tools=$(gzip_bytes "$demo"/src/worker*.js "$demo"/dist/worker/*)
ESTIMATE=$estimate TOOLS=$tools perl -pi -e 's/data-gzip-bytes="0"/data-gzip-bytes="$ENV{ESTIMATE}"/;
  s/data-tools-gzip-bytes="0"/data-tools-gzip-bytes="$ENV{TOOLS}"/' "$demo/index.html"
if ! grep -q "data-gzip-bytes=\"$estimate\"" "$demo/index.html" \
  || ! grep -q "data-tools-gzip-bytes=\"$tools\"" "$demo/index.html"; then
  echo "The demo page no longer accepts the gzip estimates" >&2
  exit 1
fi
echo "Editor first load: $estimate bytes (gzip -9 estimate; excludes the tools and CJK fonts)"
echo "All offline tools: $tools bytes more"

# Build the classic service worker from the current release's files only,
# before --previous adds older hashed files. The build ID changes whenever
# any cached asset or the service worker template changes.
sw_assets=(
  ./index.html
  ./demo.webmanifest
  ./icon-192.png
  ./icon-512.png
)
while IFS= read -r asset; do
  sw_assets+=("./$asset")
done < <(cd "$demo" && find src dist samples -type f \( -name '*.js' -o -name '*.wasm' -o -name '*.rsk' \) | LC_ALL=C sort)

build_id=$(
  (
    cd "$demo"
    shasum -a 256 "${sw_assets[@]}"
    printf '%s  examples/demo-sw.js\n' "$(shasum -a 256 "$package/examples/demo-sw.js" | awk '{print $1}')"
  ) | shasum -a 256 | cut -c1-16
)
# Two releases can load the same modules, so mark which page belongs to which.
# The service worker saves only the page with its own build ID.
BUILD=$build_id perl -pi -e 's/data-demo-build=""/data-demo-build="$ENV{BUILD}"/' "$demo/index.html"
if ! grep -q "data-demo-build=\"$build_id\"" "$demo/index.html"; then
  echo "The demo page no longer accepts the build ID" >&2
  exit 1
fi

{
  printf 'const BUILD = "%s";\n' "$build_id"
  printf 'const ASSETS = [\n'
  for i in "${!sw_assets[@]}"; do
    if (( i + 1 < ${#sw_assets[@]} )); then
      printf '  "%s",\n' "${sw_assets[$i]}"
    else
      printf '  "%s"\n' "${sw_assets[$i]}"
    fi
  done
  printf '];\n'
  cat "$package/examples/demo-sw.js"
} > "$demo/demo-sw.js"

# Check the manifest, the demo page's module imports (including that index.html
# preinitializes the same hashed reshiki.js module that editor.js imports), the
# ESM import graphs of both entry points, and that the packaged service worker
# parses as a classic script (not an ES module).
bun - "$demo/index.html" "$demo/demo.webmanifest" "$demo/demo-sw.js" \
  "$demo"/src/editor.*.js "$demo"/src/worker.*.js << 'JS'
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

const [indexPath, manifestPath, swPath, editorEntry, workerEntry] = process.argv.slice(2);
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const icons = new Set((manifest.icons ?? []).map((icon) => icon?.src));
for (const expected of ["./icon-192.png", "./icon-512.png"]) {
  if (!icons.has(expected)) {
    throw new Error(`demo.webmanifest must list ${expected}`);
  }
}

const parser = new Bun.Transpiler({ loader: "js" });
const page = readFileSync(indexPath, "utf8");
const moduleMatch = page.match(/<script\s+type="module">([\s\S]*?)<\/script>/);
if (!moduleMatch) {
  throw new Error("demo/index.html is missing its module script");
}
const pageImports = new Set(
  parser
    .scanImports(moduleMatch[1])
    .filter((dependency) => dependency.path.startsWith("."))
    .map((dependency) => resolve(dirname(indexPath), dependency.path)),
);
const editorImports = new Set(
  parser
    .scanImports(readFileSync(editorEntry, "utf8"))
    .filter((dependency) => dependency.path.startsWith("."))
    .map((dependency) => resolve(dirname(editorEntry), dependency.path)),
);
const editorWasmModule = [...editorImports].find((file) =>
  /\/dist\/editor\/reshiki\.[^/]+\.js$/.test(file),
);
if (!editorWasmModule) {
  throw new Error("editor entry does not import the hashed reshiki.js module");
}
for (const expected of [resolve(editorEntry), editorWasmModule]) {
  if (!pageImports.has(expected)) {
    throw new Error(`demo/index.html must import ${expected}`);
  }
}

const queue = [...pageImports, editorEntry, workerEntry];
const seen = new Set();
for (const file of queue) {
  if (seen.has(file)) continue;
  seen.add(file);
  for (const dependency of parser.scanImports(readFileSync(file, "utf8"))) {
    if (dependency.path.startsWith(".")) {
      queue.push(resolve(dirname(file), dependency.path));
    }
  }
}

new Function(readFileSync(swPath, "utf8"));
JS

# Older offline workers always answer /demo/?example=… with their blank editor.
# Use a path they pass through to the network. New workers cache the page once.
cp "$demo/index.html" "$demo/open.html"

# index.html can stay cached for 10 minutes after a deploy, and that page asks
# for the previous release's names. Keep the files it loads, following its
# imports, so files older than one release drop out.
if [[ -n $previous ]]; then
  old=$stage/previous
  mkdir -p "$old"
  tar -xzf "$previous" -C "$old"
  queue=index.html seen=
  while [[ -n $queue ]]; do
    file=${queue%% *}
    queue=${queue#"$file"}; queue=${queue# }
    for name in $(grep -oE '[A-Za-z0-9_-]+\.[0-9a-f]{12}\.(js|wasm)' "$old/demo/$file" | sort -u); do
      [[ " $seen " == *" $name "* ]] && continue
      seen="$seen $name"
      path=$(cd "$old/demo" && find src dist -name "$name" | head -n 1)
      [[ -n $path ]] || continue
      [[ -e $demo/$path ]] || cp "$old/demo/$path" "$demo/$path"
      if [[ $name == *.js ]]; then queue="${queue:+$queue }$path"; fi
    done
  done
fi

# No macOS metadata, which GNU tar warns about when docs.yml extracts it.
COPYFILE_DISABLE=1 tar --no-xattrs -czf "$output" -C "$stage" demo
echo "$output: $(wc -c < "$output" | tr -d ' ') bytes"
