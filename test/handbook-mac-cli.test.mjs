import assert from "node:assert/strict";
import test from "node:test";
import { latestMacRelease } from "../docs/site/mac-cli-release.js";

function release(version, tag = `siltcli-${version}-macos-arm64`) {
  const wheel = `project_silt_cli-${version}-py3-none-macosx_11_0_arm64.whl`;
  return { tag_name: tag, draft: false, published_at: "2026-01-01",
    assets: [wheel, "release.json", "release.sig", "release-public.pem"].map(name => ({ name, state: "uploaded", size: 1 })) };
}

function pages(...pages) {
  return async url => {
    const page = Number(new URL(url).searchParams.get("page"));
    return Response.json(pages[page - 1], { headers: page < pages.length ? { Link: '<next>; rel="next"' } : {} });
  };
}

test("a new signed Mac wheel updates the URL and exact install filename together", async () => {
  const previous = release("1.0.0rc4");
  const next = release("1.0.0rc10");
  const found = await latestMacRelease(pages([previous, release("9.0.0", "silt-mainnet-v1-linux-arm64")], [next]));
  assert.equal(found.version, "1.0.0rc10");
  assert.equal(found.url, "https://github.com/project-silt/silt/releases/tag/" + next.tag_name);
  assert.equal(found.wheel, next.assets[0].name);
  assert.equal((await latestMacRelease(pages([release("1.0.0"), next]))).version, "1.0.0");
});

test("incomplete, mismatched, ambiguous and unpublished releases cannot displace a usable release", async () => {
  const wrong = release("2.0.0");
  wrong.assets[0].name = release("1.0.0").assets[0].name;
  const incomplete = release("3.0.0");
  incomplete.assets.pop();
  const uploading = release("4.0.0");
  uploading.assets[0].state = "starter";
  const ambiguous = release("5.0.0");
  ambiguous.assets.push({...ambiguous.assets[0], name: ambiguous.assets[0].name.replace("11_0","12_0")});
  const invalid = [wrong, incomplete, uploading, ambiguous, {...release("9.0.0"), draft: true}];
  assert.equal(await latestMacRelease(pages(invalid)), null);
  assert.equal((await latestMacRelease(pages([...invalid, release("1.2.3")]))).version, "1.2.3");
});

test("a multi-platform release supplies its Mac wheel", async () => {
  const multi = release("1.0.0rc5", "siltcli-1.0.0rc5");
  multi.assets.push(...["manylinux_2_36_x86_64", "manylinux_2_36_aarch64"].map(tag =>
    ({ name: `project_silt_cli-1.0.0rc5-py3-none-${tag}.whl`, state: "uploaded", size: 1 })));
  const found = await latestMacRelease(pages([release("1.0.0rc4"), multi]));
  assert.equal(found.version, "1.0.0rc5");
  assert.equal(found.wheel, "project_silt_cli-1.0.0rc5-py3-none-macosx_11_0_arm64.whl");
});
