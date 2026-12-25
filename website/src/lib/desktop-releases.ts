export type Channel = "stable" | "nightly";

const releases = "https://github.com/Ameyanagi/ReShiki/releases";
const api = "https://api.github.com/repos/Ameyanagi/ReShiki/releases";
export const releasePages = {
  stable: `${releases}/latest`,
  nightly: `${releases}?q=nightly&expanded=true`,
};

export interface DesktopRelease {
  version: string;
  publishedAt: string;
  page: string;
  asset(suffix: string): string | undefined;
}

// Match the two channels in src/updates.rs. GitHub excludes prereleases from
// /latest, and the release list also contains the web demo and model weights.
const tags = {
  stable: /^v(\d+\.\d+\.\d+)$/,
  nightly: /^nightly-(\d+\.\d+\.\d+-nightly\.[1-9]\d{7}\.[1-9]\d*\.[1-9]\d*)$/,
};

export async function getDesktopRelease(channel: Channel): Promise<DesktopRelease | undefined> {
  try {
    const response = await fetch(channel === "stable" ? `${api}/latest` : api, {
      signal: AbortSignal.timeout(5000),
      cache: "no-cache",
    });
    if (!response.ok) return;
    const data = await response.json();
    const candidates = channel === "stable" ? [data] : data;
    if (!Array.isArray(candidates)) return;

    let latest: DesktopRelease | undefined;
    for (const release of candidates) {
      if (
        release?.draft !== false ||
        release.prerelease !== (channel === "nightly") ||
        typeof release.tag_name !== "string" ||
        typeof release.published_at !== "string" ||
        !Number.isFinite(Date.parse(release.published_at)) ||
        !Array.isArray(release.assets)
      )
        continue;

      const tag: string = release.tag_name;
      const version = tags[channel].exec(tag)?.[1];
      if (!version) continue;
      // Several builds can share a date. Compare run and retry numbers numerically.
      if (latest && version.localeCompare(latest.version, "en", { numeric: true }) <= 0) continue;

      const files = new Set<string>();
      for (const file of release.assets) {
        if (file?.state === "uploaded") files.add(file.name);
      }
      latest = {
        version,
        publishedAt: release.published_at,
        page: `${releases}/tag/${tag}`,
        asset(suffix) {
          const name = suffix === "SHA256SUMS" ? suffix : `reshiki-${version}-${suffix}`;
          if (files.has(name)) return `${releases}/download/${tag}/${name}`;
        },
      };
    }
    return latest;
  } catch {
    // Each channel has its own static release link if GitHub is unavailable.
    return;
  }
}
