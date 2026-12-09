// The CLI shares a repository with the founding node, and Mac wheels can be prereleases.
const releases = "https://api.github.com/repos/project-silt/silt/releases";
// Mac-only tags end in -macos-arm64; multi-platform tags (from rc5) carry the Mac wheel beside the Linux ones.
const tagPattern = /^siltcli-((\d+)\.(\d+)\.(\d+)(?:rc(\d+))?)(?:-macos-arm64)?$/;
const verificationFiles = ["release.json", "release.sig", "release-public.pem"];

function macRelease(release) {
  const match = tagPattern.exec(release.tag_name);
  if (!match || release.draft || !release.published_at) return null;
  const assets = release.assets.filter(asset => asset.state === "uploaded" && asset.size > 0)
    .map(asset => asset.name);
  if (!verificationFiles.every(name => assets.includes(name))) return null;
  const version = match[1];
  const prefix = "project_silt_cli-" + version + "-py3-none-";
  const wheels = assets.filter(name => name.startsWith(prefix) &&
    /^macosx_\d+_\d+_arm64\.whl$/.test(name.slice(prefix.length)));
  if (wheels.length !== 1) return null;
  return {
    version, wheel: wheels[0], url: "https://github.com/project-silt/silt/releases/tag/" + release.tag_name,
    order: [Number(match[2]), Number(match[3]), Number(match[4]), match[5] ? Number(match[5]) : Infinity],
  };
}

function newer(a, b) {
  for (let i = 0; i < a.order.length; i++) {
    if (a.order[i] !== b.order[i]) return a.order[i] > b.order[i];
  }
  return false;
}

export async function latestMacRelease(request = fetch) {
  let latest = null;
  for (let page = 1; ; page++) {
    const response = await request(releases + "?per_page=100&page=" + page,
      { credentials: "omit", referrerPolicy: "no-referrer" });
    if (!response.ok) throw new Error("Mac CLI release listing unavailable");
    for (const release of await response.json()) {
      const candidate = macRelease(release);
      if (candidate && (!latest || newer(candidate, latest))) latest = candidate;
    }
    if (!response.headers.get("Link")?.includes('rel="next"')) return latest;
  }
}
