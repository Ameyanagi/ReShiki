"""Package the browser module graph without building WebAssembly."""

import hashlib
import json
import os
import re
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def is_hashed_bundle_file(name: str) -> bool:
    return name.startswith(("demo/src/", "demo/dist/")) and name.endswith((".js", ".wasm"))


def parse_service_worker_header(source: str) -> tuple[str, list[str], str]:
    match = re.match(
        r'^const BUILD = "([^"]+)";\nconst ASSETS = (\[.*?\]);\n',
        source,
        re.DOTALL,
    )
    if match is None:
        raise AssertionError("demo-sw.js does not start with BUILD and ASSETS declarations")
    return match[1], json.loads(match[2]), source[match.end() :]


@unittest.skipUnless(shutil.which("node"), "The preview publisher runs under Node")
class BrowserXtbPackageTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.script = self.root / "scripts/prepare_browser_xtb.mjs"
        self.script.parent.mkdir()
        shutil.copy(ROOT / "scripts" / self.script.name, self.script)
        self.package = self.root / "packages/xtb"
        self.dist = self.package / "dist"
        licenses = self.dist / "licenses"
        licenses.mkdir(parents=True)
        shutil.copy(ROOT / "packages/xtb/package.json", self.package)
        for name in (
            "index.js",
            "index.d.ts",
            "worker.js",
            "reshiki_xtb_web.js",
            "reshiki_xtb_web_bg.wasm",
        ):
            (self.dist / name).touch()
        for name in ("LICENSE", "LICENSE-MIT", "LICENSE-APACHE", "NOTICE"):
            shutil.copy(ROOT / name, licenses)
        self.notices = licenses / "THIRD-PARTY-NOTICES.txt"
        self.notices.write_text(
            "\n".join(f"licenses/axtb/{f.name}" for f in (ROOT / "licenses/axtb").iterdir())
        )

    def test_only_a_web_preview_gets_a_versioned_source_offer(self):
        notice = self.dist / "NOTICE.txt"
        stable = subprocess.run(["node", self.script, "0.18.0"], capture_output=True)
        self.assertNotEqual(stable.returncode, 0)
        self.assertFalse(notice.exists())

        subprocess.run(["node", self.script, "--local"], check=True)
        self.assertNotIn("/releases/download/", notice.read_text())
        version = "0.18.1-0.web.123456"
        subprocess.run(["node", self.script, version], check=True)
        text = notice.read_text()
        self.assertIn(
            f"https://github.com/Ameyanagi/ReShiki/releases/download/web-demo/reshiki-{version}-source.tar.gz",
            text,
        )
        self.assertIn("workerUrl", text)
        self.assertNotIn("Local build", text)
        for file in self.notices.parent.iterdir():
            self.assertIn(file.read_text(), text)

        self.notices.write_text("licenses/axtb/COPYING")
        missing = subprocess.run(["node", self.script, version], capture_output=True)
        self.assertNotEqual(missing.returncode, 0)

    def test_only_the_engine_tarball_includes_the_browser_worker(self):
        npm = shutil.which("npm")
        if npm is None:
            self.skipTest("Checking the package contents requires npm")

        def contents(package):
            listing = subprocess.check_output(
                [npm, "pack", "--dry-run", "--json", "--offline", "--ignore-scripts"],
                cwd=package,
            )
            return {f["path"] for f in json.loads(listing)[0]["files"]}

        subprocess.run(["node", self.script, "0.18.1-0.web.123456"], check=True)
        engine = contents(self.package)
        self.assertEqual(
            engine,
            {
                "package.json",
                "dist/index.js",
                "dist/index.d.ts",
                "dist/worker.js",
                "dist/reshiki_xtb_web.js",
                "dist/reshiki_xtb_web_bg.wasm",
                "dist/NOTICE.txt",
            },
        )
        # A developer may still have the former preview under headless/dist.
        headless = self.root / "packages/headless"
        shutil.copytree(self.dist, headless / "dist/xtb")
        shutil.copy(ROOT / "packages/headless/package.json", headless)
        (headless / "dist/wasm").mkdir()
        (headless / "dist/wasm/reshiki_web_bg.wasm").touch()
        self.assertEqual(contents(headless), {"package.json", "dist/wasm/reshiki_web_bg.wasm"})


@unittest.skipUnless(
    os.name == "posix"
    and all(shutil.which(tool) for tool in ["bun", "bash", "perl", "shasum", "gzip", "tar"]),
    "The demo packager requires Bun and its POSIX packaging tools",
)
class WebDemoPackagingTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / "scripts").mkdir()
        shutil.copy(ROOT / "scripts/package_web_demo.sh", self.root / "scripts")
        (self.root / "Cargo.toml").write_text('version = "1.0.0"\n')
        self.branding = self.root / "assets/branding/exports/light"
        self.branding.mkdir(parents=True)
        for icon in ("icon-192.png", "icon-512.png"):
            shutil.copy(ROOT / "assets/branding/exports/light" / icon, self.branding / icon)
        self.package = self.root / "packages/editor"
        shutil.copytree(ROOT / "packages/editor/src", self.package / "src")
        (self.package / "examples").mkdir()
        samples = Path("website/public/examples")
        (self.root / samples).mkdir(parents=True)
        for drawing in (ROOT / samples).glob("*.rsk"):
            shutil.copy(drawing, self.root / samples)
        for example in ("demo.html", "demo.webmanifest", "demo-sw.js", "demo-examples.js"):
            shutil.copy(ROOT / "packages/editor/examples" / example, self.package / "examples")
        for folder, name in [("editor", "reshiki"), ("worker", "reshiki_web_worker")]:
            dist = self.package / "dist" / folder
            dist.mkdir(parents=True)
            (dist / f"{name}.js").write_text(
                f'export const url = new URL("{name}_bg.wasm", import.meta.url);\n'
                # This resembles a wasm-bindgen import key, not a module request.
                f'export const imports = {{ "./{name}_bg.js": {{}} }};\n'
            )
            (dist / f"{name}_bg.wasm").write_bytes(b"\0asm\x01\0\0\0")
        (self.package / "dist/licenses").mkdir()
        (self.package / "dist/licenses/LICENSE").write_text("Fixture\n")

    def package_demo(self, name="demo.tar.gz", previous=None, *, succeeds=True):
        archive = self.root / name
        command = ["bash", str(self.root / "scripts/package_web_demo.sh")]
        if previous is not None:
            command += ["--previous", str(previous)]
        result = subprocess.run(command + [str(archive)], text=True, capture_output=True)
        if not succeeds:
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertFalse(archive.exists())
            return result.stderr
        self.assertEqual(result.returncode, 0, result.stderr)
        with tarfile.open(archive) as tar:
            files = {}
            for member in tar.getmembers():
                if member.isfile():
                    data = tar.extractfile(member)
                    assert data is not None
                    files[member.name] = data.read()
        return archive, files

    def test_helpers_are_hashed_referenced_and_counted_in_the_first_download(self):
        _, files = self.package_demo()
        for name, data in files.items():
            if is_hashed_bundle_file(name):
                self.assertEqual(name.split(".")[-2], hashlib.sha256(data).hexdigest()[:12])
        for parent, helper in [
            ("editor", "initialization"),
            ("editor", "xtb"),
            ("worker", "worker-handler"),
        ]:
            helper_name = next(name for name in files if f"/src/{helper}." in name)
            parent_data = next(data for name, data in files.items() if f"/src/{parent}." in name)
            self.assertIn(Path(helper_name).name.encode(), parent_data)
        first_load = [
            data
            for name, data in files.items()
            if any(
                prefix in name
                for prefix in [
                    "/src/editor.",
                    "/src/fonts.",
                    "/src/initialization.",
                    "/src/xtb.",
                    "/dist/editor/reshiki.",
                    "/dist/editor/reshiki_bg.",
                ]
            )
        ]
        self.assertEqual(len(first_load), 6)
        # The larger tools download on use, or all at once on request.
        tools = [
            data
            for name, data in files.items()
            if re.match(r"demo/(dist/worker/|src/worker[.-])", name)
        ]
        self.assertEqual(len(tools), 4)
        page = files["demo/index.html"].decode()
        for attribute, group in [("gzip-bytes", first_load), ("tools-gzip-bytes", tools)]:
            estimate = sum(
                len(
                    subprocess.run(
                        ["gzip", "-9nc"], input=data, capture_output=True, check=True
                    ).stdout
                )
                for data in group
            )
            match = re.search(rf'data-{attribute}="(\d+)"', page)
            assert match is not None
            self.assertEqual(int(match[1]), estimate)
        self.assertEqual(files["demo/licenses/LICENSE"], b"Fixture\n")

    def test_packages_manifest_icons_and_classic_service_worker(self):
        _, files = self.package_demo()
        self.assertEqual(files["demo/open.html"], files["demo/index.html"])
        page = files["demo/index.html"].decode()
        self.assertIn('href="./demo.webmanifest"', page)
        self.assertRegex(page, r'import\("\./src/demo-examples\.[0-9a-f]{12}\.js"\)')
        self.assertRegex(
            page,
            r"""register\(["']\./demo-sw\.js["'],\s*\{\s*scope:\s*["']\./["']\s*\}\)""",
        )

        manifest = json.loads(files["demo/demo.webmanifest"].decode())
        icon_srcs = [icon["src"] for icon in manifest["icons"]]
        self.assertEqual(icon_srcs, ["./icon-192.png", "./icon-512.png"])
        for icon in manifest["icons"]:
            name = Path(icon["src"]).name
            data = files["demo/" + name]
            self.assertTrue(data.startswith(PNG_MAGIC), name)
            self.assertEqual(data, (self.branding / name).read_bytes())
            width = int.from_bytes(data[16:20], "big")
            height = int.from_bytes(data[20:24], "big")
            self.assertEqual(icon["sizes"], f"{width}x{height}")

        sw_source = files["demo/demo-sw.js"].decode()
        build_id, assets, body = parse_service_worker_header(sw_source)
        self.assertTrue(build_id)
        self.assertIn(f'data-demo-build="{build_id}"', page)
        self.assertEqual(body, (self.package / "examples/demo-sw.js").read_text())

        examples = set(re.findall(r'<option value="([a-z0-9-]+)"', page))
        self.assertIn("diels-alder", examples)
        drawings = {f"demo/samples/{slug}.rsk" for slug in examples}
        self.assertEqual(drawings, {name for name in files if name.endswith(".rsk")})
        for name in drawings:
            original = ROOT / "website/public/examples" / Path(name).name
            self.assertEqual(files[name], original.read_bytes())
        expected_assets = [
            "./index.html",
            "./demo.webmanifest",
            "./icon-192.png",
            "./icon-512.png",
            *sorted(
                f"./{name.removeprefix('demo/')}"
                for name in files
                if is_hashed_bundle_file(name) or name in drawings
            ),
        ]
        self.assertEqual(assets, expected_assets)
        self.assertNotIn("./demo-sw.js", assets)
        self.assertNotIn("./VERSION", assets)
        self.assertFalse(any(asset.startswith("./licenses/") for asset in assets))

        # Every hashed asset referenced in index.html must appear in ASSETS so the
        # service worker's install-time consistency check passes.
        asset_basenames = {Path(asset).name for asset in assets}
        referenced = re.findall(r"[\w-]+\.[0-9a-f]{12}\.(?:js|wasm)", page)
        self.assertTrue(referenced)
        for name in referenced:
            self.assertIn(name, asset_basenames)

    def test_service_worker_build_id_changes_on_any_asset_or_template_change(self):
        _, baseline_files = self.package_demo("baseline.tar.gz")
        baseline_build, baseline_assets, _ = parse_service_worker_header(
            baseline_files["demo/demo-sw.js"].decode()
        )

        mutations = [
            ("demo.html", self.package / "examples/demo.html", b"\n<!-- changed -->\n"),
            ("demo-examples.js", self.package / "examples/demo-examples.js", b"\n// changed\n"),
            ("aspirin.rsk", self.root / "website/public/examples/aspirin.rsk", b"\n"),
            ("demo.webmanifest", self.package / "examples/demo.webmanifest", b"\n"),
            ("icon-192.png", self.branding / "icon-192.png", b"\x00"),
            ("icon-512.png", self.branding / "icon-512.png", b"\x00"),
            ("fonts.js", self.package / "src/fonts.js", b"\n// changed\n"),
            ("xtb.js", self.package / "src/xtb.js", b"\n// changed\n"),
            ("reshiki_bg.wasm", self.package / "dist/editor/reshiki_bg.wasm", b"\x00"),
            (
                "reshiki_web_worker_bg.wasm",
                self.package / "dist/worker/reshiki_web_worker_bg.wasm",
                b"\x00",
            ),
            ("demo-sw.js", self.package / "examples/demo-sw.js", b"\n// changed\n"),
        ]
        for label, path, suffix in mutations:
            with self.subTest(changed=label):
                original = path.read_bytes()
                try:
                    path.write_bytes(original + suffix)
                    _, files = self.package_demo(f"mutated-{label}.tar.gz")
                    build_id, _, _ = parse_service_worker_header(files["demo/demo-sw.js"].decode())
                    self.assertNotEqual(build_id, baseline_build)
                finally:
                    path.write_bytes(original)

        # Packaging the same release against an older --previous archive must not
        # change BUILD or add previous-release files to ASSETS.
        old_fonts = self.package / "src/fonts.js"
        original_fonts = old_fonts.read_text()
        try:
            old_fonts.write_text(original_fonts + "\n// older release\n")
            previous, _ = self.package_demo("older.tar.gz")
        finally:
            old_fonts.write_text(original_fonts)
        _, with_previous_files = self.package_demo("with-previous.tar.gz", previous=previous)
        build_with_prev, assets_with_prev, _ = parse_service_worker_header(
            with_previous_files["demo/demo-sw.js"].decode()
        )
        self.assertEqual(build_with_prev, baseline_build)
        self.assertEqual(assets_with_prev, baseline_assets)

    def test_service_worker_rejects_es_module_template(self):
        source = self.package / "examples/demo-sw.js"
        original = source.read_text()
        try:
            source.write_text(original + "\nexport const bad = 1;\n")
            self.package_demo(succeeds=False)
        finally:
            source.write_text(original)

    def test_missing_editor_or_worker_dependency_fails_packaging(self):
        for parent in ["editor", "worker-handler"]:
            with self.subTest(parent=parent):
                source = self.package / "src" / f"{parent}.js"
                original = source.read_text()
                try:
                    source.write_text(original + '\nimport "./missing-helper.js";\n')
                    self.assertIn("missing-helper.js", self.package_demo(succeeds=False))
                finally:
                    source.write_text(original)

    def test_previous_archive_keeps_the_previous_hashed_helpers(self):
        previous, old_files = self.package_demo("previous.tar.gz")
        old_build, old_assets, _ = parse_service_worker_header(
            old_files["demo/demo-sw.js"].decode()
        )
        for helper in ["initialization", "xtb", "worker-handler"]:
            source = self.package / "src" / f"{helper}.js"
            source.write_text(source.read_text() + "\n// Next release.\n")
        _, files = self.package_demo(previous=previous)
        for name, data in old_files.items():
            if is_hashed_bundle_file(name):
                self.assertEqual(files.get(name), data, name)
        for helper in ["initialization", "xtb", "worker-handler"]:
            self.assertEqual(sum(f"/src/{helper}." in name for name in files), 2)

        new_build, new_assets, _ = parse_service_worker_header(files["demo/demo-sw.js"].decode())
        self.assertNotEqual(new_build, old_build)
        old_only_assets = {
            f"./{name.removeprefix('demo/')}" for name in old_files if is_hashed_bundle_file(name)
        } - set(new_assets)
        self.assertTrue(old_only_assets)
        for asset in old_only_assets:
            self.assertNotIn(asset, new_assets)
        self.assertNotEqual(new_assets, old_assets)
        self.assertEqual(files["demo/licenses/LICENSE"], b"Fixture\n")

    def test_packaged_demo_startup_preinitializes_matching_module_and_registers_sw_after_mount(
        self,
    ):
        wasm_bytes = b"\0asm\x01\0\0\0" + b"\x00" * 4088
        (self.package / "dist/editor/reshiki_bg.wasm").write_bytes(wasm_bytes)
        (self.package / "dist/editor/reshiki.js").write_text(
            """\
export const url = new URL("reshiki_bg.wasm", import.meta.url);
export const imports = { "./reshiki_bg.js": {} };
let wasm;
export const state = {
  loads: [],
  fallbackFetches: 0,
  workerConfigs: [],
  mountArgs: [],
  events: [],
};
export default async function load(input) {
  const isResponse = input?.module_or_path instanceof Response;
  state.loads.push(input === undefined ? "default" : isResponse ? "response" : typeof input);
  state.events.push(input === undefined ? "load:default" : "load:preinit");
  if (wasm !== undefined) return wasm;
  if (isResponse) {
    wasm = { bytes: new Uint8Array(await input.module_or_path.arrayBuffer()) };
    return wasm;
  }
  state.fallbackFetches += 1;
  const response = await fetch(url.href);
  wasm = { bytes: new Uint8Array(await response.arrayBuffer()) };
  return wasm;
}
export function setWorker(factory, renderBundled) {
  state.workerConfigs.push({ hasFactory: typeof factory === "function", renderBundled });
  state.events.push(`setWorker:${renderBundled}`);
}
export function addFont() {}
export function onCrash() {}
export async function mount(...args) {
  state.mountArgs.push({ hasElement: Boolean(args[0]), title: args[4] });
  state.events.push("mount");
}
export function isDirty() {
  return false;
}
export function onChange() {}
export function onDirtyChange() {}
export function onTitleChange() {}
export function onTabChange() {}
export function onSave() {}
export function onOpen() {}
export function destroy() {}
"""
        )

        archive, files = self.package_demo("startup.tar.gz")
        extract_dir = self.root / "extracted"
        extract_dir.mkdir()
        with tarfile.open(archive) as tar:
            tar.extractall(extract_dir, filter="data")

        page = files["demo/index.html"].decode()
        script_match = re.search(r'<script\s+type="module">([\s\S]*?)</script>', page)
        assert script_match is not None
        (extract_dir / "demo/__startup_script.mjs").write_text(script_match[1])

        link_match = re.search(r'<link\b[^>]*\bid="demo-wasm"[^>]*>', page)
        assert link_match is not None
        link_tag = link_match[0]

        def attr(name: str) -> str:
            match = re.search(rf'\b{re.escape(name)}="([^"]*)"', link_tag)
            assert match is not None, f"Missing {name} on #demo-wasm"
            return match[1]

        wasm_href = attr("href")
        wasm_media = attr("media")
        data_bytes = attr("data-bytes")
        data_gzip_bytes = attr("data-gzip-bytes")
        self.assertEqual(int(data_bytes), len(wasm_bytes))
        self.assertGreater(int(data_gzip_bytes), 0)

        reshiki_js = next(
            name.removeprefix("demo/") for name in files if "/dist/editor/reshiki." in name
        )
        compressed_size = len(
            subprocess.run(
                ["gzip", "-9nc"], input=wasm_bytes, capture_output=True, check=True
            ).stdout
        )
        self.assertLess(compressed_size, len(wasm_bytes))

        runner = """\
import { readFileSync } from "node:fs";
import { join } from "node:path";

const [demoDir, reshikiRel, wasmHref, wasmMedia, dataBytes, dataGzipBytes, compressedSize] =
  process.argv.slice(2);
const wasmFile = join(demoDir, wasmHref);
const wasmData = readFileSync(wasmFile);
const reshikiMod = await import(join(demoDir, reshikiRel));
const events = reshikiMod.state.events;

const fetchCalls = [];
const progressValues = [];
const labels = [];
const swRegistrations = [];
let failedMessage = "";

let finish;
let fail;
const done = new Promise((resolve, reject) => {
  finish = resolve;
  fail = reject;
});

const bar = {
  _value: 0,
  get value() { return this._value; },
  set value(v) {
    this._value = v;
    progressValues.push(v);
  },
};
const label = {
  _text: "",
  get textContent() { return this._text; },
  set textContent(v) {
    this._text = v;
    labels.push(v);
  },
};
const failedError = {
  get textContent() { return failedMessage; },
  set textContent(v) { failedMessage = v; },
};
const failed = {
  _hidden: true,
  get hidden() { return this._hidden; },
  set hidden(v) {
    this._hidden = v;
    if (v === false) queueMicrotask(() => fail(new Error(failedMessage || "startup failed")));
  },
  querySelector(selector) {
    return selector === "p" ? failedError : { addEventListener() {} };
  },
};
const estimate = { textContent: "" };
const notice = { hidden: true };
const closeButton = { focus() {}, addEventListener() {} };
const offline = {
  _text: "",
  get textContent() { return this._text; },
  set textContent(v) {
    this._text = v;
    if (v === "2D ready offline. Tools download as needed.") queueMicrotask(finish);
  },
};
const retry = {
  _hidden: true,
  get hidden() { return this._hidden; },
  set hidden(v) {
    this._hidden = v;
    if (v === false) queueMicrotask(() => fail(new Error(offline.textContent || "offline failed")));
  },
  addEventListener() {},
};
const tools = { hidden: true, textContent: "", dataset: { toolsGzipBytes: "9400000" }, addEventListener() {} };
const loading = {
  removed: false,
  remove() {
    this.removed = true;
    events.push("loading.remove");
  },
};
const phone = { hidden: true, querySelector: () => ({ addEventListener() {} }) };
const progress = {
  hidden: true,
  querySelector(selector) {
    return selector === "progress" ? bar : label;
  },
};
const editorEl = { id: "editor", replaceChildren() {}, addEventListener() {} };
const wasmEl = {
  href: new URL(wasmHref, "https://reshiki.com/demo/").href,
  media: wasmMedia,
  dataset: { bytes: dataBytes, gzipBytes: dataGzipBytes },
};
const elements = {
  "demo-wasm": wasmEl,
  "demo-loading": loading,
  "demo-phone": phone,
  "demo-start": new EventTarget(),
  "demo-preview": { hidden: false },
  "demo-menu-toggle": new EventTarget(),
  "demo-progress": progress,
  "demo-failed": failed,
  "demo-estimate": estimate,
  "demo-examples": { disabled: true },
  "demo-example": { options: [], addEventListener() {} },
  "demo-open-example": { addEventListener() {} },
  "demo-example-status": { textContent: "" },
  "demo-example-retry": { hidden: true },
  "demo-notice": notice,
  "demo-close": closeButton,
  "demo-offline": offline,
  "demo-offline-retry": retry,
  "demo-offline-tools": tools,
  editor: editorEl,
};

globalThis.window = globalThis;
globalThis.location = { pathname: "/demo/", href: "https://reshiki.com/demo/", reload() {} };
globalThis.addEventListener = () => {};
globalThis.Worker = class Worker {};
globalThis.matchMedia = (query) => ({ matches: query === wasmMedia, addEventListener() {} });
globalThis.document = {
  activeElement: null,
  addEventListener() {},
  documentElement: { style: { removeProperty() {} } },
  body: { removeAttribute() {} },
  getElementById: (id) => elements[id],
  createElement: () => ({ getContext: () => ({}) }),
};
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  value: {
    gpu: {},
    serviceWorker: {
      getRegistration() {
        return Promise.resolve(undefined);
      },
      register(url, options) {
        events.push("sw.register");
        swRegistrations.push([url, options]);
        return Promise.resolve({
          active: {
            state: "activated",
            addEventListener() {},
            postMessage(message, [port]) {
              events.push(`sw:${message}`);
              port.postMessage("drawing");
            },
          },
        });
      },
    },
  },
});
globalThis.fetch = async (url) => {
  const href = String(url);
  fetchCalls.push(href);
  events.push("fetch");
  if (href !== wasmEl.href) return new Response("not found", { status: 404 });
  // Deliver decoded bytes in 3 chunks while reporting the smaller compressed Content-Length.
  const chunks = [
    wasmData.subarray(0, 1024),
    wasmData.subarray(1024, 3072),
    wasmData.subarray(3072),
  ];
  const stream = new ReadableStream({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(chunk);
      controller.close();
    },
  });
  return new Response(stream, {
    status: 200,
    headers: {
      "Content-Type": "application/wasm",
      "Content-Encoding": "gzip",
      "Content-Length": compressedSize,
    },
  });
};

await import(join(demoDir, "__startup_script.mjs"));
await Promise.race([
  done,
  new Promise((_, reject) => setTimeout(() => reject(new Error("startup timed out")), 5000)),
]);

console.log(
  JSON.stringify({
    fetchCalls,
    progressValues,
    labels,
    swRegistrations,
    loadingRemoved: loading.removed,
    hasEditor: Boolean(globalThis.window.editor),
    estimateText: estimate.textContent,
    offlineText: offline.textContent,
    offlineRetryHidden: retry.hidden,
    toolsHidden: tools.hidden,
    toolsText: tools.textContent,
    noticeHidden: notice.hidden,
    state: reshikiMod.state,
  }),
);
"""
        result = subprocess.run(
            [
                "bun",
                "-",
                str(extract_dir / "demo"),
                reshiki_js,
                wasm_href,
                wasm_media,
                data_bytes,
                data_gzip_bytes,
                str(compressed_size),
            ],
            input=runner,
            text=True,
            capture_output=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)

        expected_wasm_url = f"https://reshiki.com/demo/{wasm_href.removeprefix('./')}"
        self.assertEqual(report["fetchCalls"], [expected_wasm_url])
        self.assertEqual(report["progressValues"], [0.25, 0.75, 1])
        self.assertEqual(
            report["labels"],
            [
                "Downloading the editor… 25%",
                "Downloading the editor… 75%",
                "Downloading the editor… 100%",
                "Starting the editor…",
            ],
        )
        self.assertIn("compressed", report["estimateText"])
        self.assertEqual(report["state"]["loads"], ["response", "default"])
        self.assertEqual(report["state"]["fallbackFetches"], 0)
        # The page's own factory replaces the editor's before the first job can start.
        self.assertEqual(
            report["state"]["workerConfigs"], [{"hasFactory": True, "renderBundled": True}] * 2
        )
        self.assertEqual(report["state"]["mountArgs"], [{"hasElement": True, "title": True}])
        self.assertTrue(report["loadingRemoved"])
        self.assertTrue(report["hasEditor"])
        self.assertEqual(report["offlineText"], "2D ready offline. Tools download as needed.")
        self.assertTrue(report["offlineRetryHidden"])
        self.assertFalse(report["toolsHidden"])
        self.assertEqual(report["toolsText"], "Keep all tools offline (9 MB)")
        self.assertFalse(report["noticeHidden"])
        self.assertEqual(report["swRegistrations"], [["./demo-sw.js", {"scope": "./"}]])
        self.assertEqual(
            report["state"]["events"],
            [
                "fetch",
                "load:preinit",
                "load:default",
                "setWorker:true",
                "setWorker:true",
                "mount",
                "loading.remove",
                "sw.register",
                "sw:ensure-offline",
            ],
        )


if __name__ == "__main__":
    unittest.main()
