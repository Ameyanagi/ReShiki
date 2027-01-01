// Exercise both channels without depending on the live release list or GitHub quotas.
import assert from "node:assert/strict";
import { getDesktopRelease, releasePages } from "../src/lib/desktop-releases.ts";

const base = "https://github.com/Ameyanagi/ReShiki/releases";
const api = "https://api.github.com/repos/Ameyanagi/ReShiki/releases";
const version = "1.2.3-nightly.20261008.132.10";
const nightly = {
  draft: false,
  prerelease: true,
  published_at: "2026-10-09T01:02:03Z",
  tag_name: `nightly-${version}`,
  assets: [
    {
      name: `reshiki-${version}-macos-arm64.zip`,
      state: "uploaded",
      browser_download_url: "https://example.org",
    },
    { name: `reshiki-${version}-macos-arm64.dmg`, state: "starter" },
    { name: "reshiki-1.2.3-macos-x64.dmg", state: "uploaded" },
    { name: "SHA256SUMS", state: "uploaded" },
  ],
};
const stable = { ...nightly, prerelease: false, tag_name: "v1.2.3" };
const ignored = [
  stable,
  { ...nightly, tag_name: "web-demo" },
  { ...nightly, tag_name: "nightly-9.9.9-beta" },
  { ...nightly, tag_name: nightly.tag_name + "/invalid" },
  { ...nightly, draft: true, tag_name: "nightly-1.2.3-nightly.20261010.400.1" },
  { ...nightly, prerelease: false },
  { ...nightly, published_at: null },
  { ...nightly, assets: null },
];
const list = [
  ...ignored,
  { ...nightly, tag_name: "nightly-1.2.3-nightly.20261008.99.12" },
  nightly,
  { ...nightly, tag_name: "nightly-1.2.3-nightly.20261008.132.9" },
];
const requests = [];
globalThis.fetch = async (url, options) => {
  requests.push([url, options.cache]);
  return Response.json(url === api + "/latest" ? stable : list);
};
const [release, preview] = await Promise.all([
  getDesktopRelease("stable"),
  getDesktopRelease("nightly"),
]);
assert.deepEqual(requests, [
  [api + "/latest", "no-cache"],
  [api, "no-cache"],
]);
assert.equal(release.page, base + "/tag/v1.2.3");
assert.equal(release.asset("macos-x64.dmg"), base + "/download/v1.2.3/reshiki-1.2.3-macos-x64.dmg");
assert.equal(release.asset("macos-arm64.zip"), undefined);
assert.equal(preview.version, version);
assert.equal(preview.publishedAt, nightly.published_at);
assert.equal(preview.page, base + "/tag/" + nightly.tag_name);
assert.equal(
  preview.asset("macos-arm64.zip"),
  `${base}/download/nightly-${version}/reshiki-${version}-macos-arm64.zip`,
);
assert.equal(preview.asset("SHA256SUMS"), `${base}/download/nightly-${version}/SHA256SUMS`);
assert.equal(preview.asset("macos-arm64.dmg"), undefined);
assert.equal(preview.asset("macos-x64.dmg"), undefined);
assert.equal(releasePages.stable, base + "/latest");
assert.match(releasePages.nightly, /\?q=nightly/);

globalThis.fetch = async () => Response.json(ignored);
assert.equal(await getDesktopRelease("nightly"), undefined);
for (const failure of [
  async () => Response.json(nightly),
  async () => new Response("Rate limited", { status: 403 }),
  async () => new Response("Invalid JSON"),
  async () => {
    throw new Error("Offline");
  },
]) {
  globalThis.fetch = failure;
  assert.equal(await getDesktopRelease("stable"), undefined);
  assert.equal(await getDesktopRelease("nightly"), undefined);
}
console.log("Verified desktop release selection, package links and offline fallbacks.");
