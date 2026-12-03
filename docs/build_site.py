# /// script
# requires-python = ">=3.9"
# dependencies = ["markdown-it-py==3.0.0"]
# ///
"""Build the offline handbook from the user guides in this checkout."""
import hashlib
import json
import re
from html import escape
from html.parser import HTMLParser
from pathlib import Path
from shutil import copyfile
from collections import deque
from urllib.parse import quote, unquote, urlsplit

from markdown_it import MarkdownIt

DOCS = Path(__file__).resolve().parent
ROOT = DOCS.parent
SITE = DOCS / "site"
PAGES = [
    ("network", "How Silt works", "Start here"),
    ("tokenomics", "SILT tokenomics", "Start here"),
    ("launch", "Nodes & mainnet launch", "Start here"),
    ("siltcli", "siltcli", "Use Silt"),
    ("browser-wallet", "Browser wallet", "Use Silt"),
    ("alpha-markets", "Alpha Market", "Use Silt"),
    ("subnet-guide", "Subnet participants", "Build a subnet"),
    ("bittensor-pilot", "Bring a Bittensor subnet", "Build a subnet"),
    ("developers", "RPC & extrinsics", "Build a subnet"),
    ("review", "Audit & readiness", "Protocol"),
]
# Public guides describe current behavior directly. Put Silt release comparisons
# and pinned reproduction commands in the audit record or linked archives.
SOURCE = {DOCS / (slug + ".md"): slug + ".html" for slug, _, _ in PAGES}
SOURCE[ROOT / "OVERVIEW.md"] = "litepaper.html"
for report in ("audit-protocol", "audit-clients", "audit-reference"):
    SOURCE[DOCS / (report + ".md")] = report + ".html"
READER = MarkdownIt("commonmark", {"html": False}).enable("table")
NOTICES = {
    ROOT / "LICENSE": ("silt-license.txt", "Silt license"),
    ROOT / "NOTICE": ("silt-notices.txt", "Silt notices"),
    ROOT / "tools/silt-wallet/LICENSE": ("wallet-license.txt", "Wallet fork license"),
    ROOT / "tools/silt-wallet/SILT-NOTICE": ("wallet-notices.txt", "Wallet fork attribution"),
}
ICONS = {
    "network": "M3 18h5l5-5h8 M3 13h5l5-5h8 M3 8h5l5-5h8",
    "launch": "M4 16l6-6 4 4 6-9 M15 5h5v5",
    "tokenomics": "M3 5h5v5h6v4h7 M3 19h18",
    "siltcli": "M3 5h18v14H3z M6 9l3 3-3 3 M12 15h5",
    "browser-wallet": "M4 6h15v4 M3 8h17v12H3z M15 12h6v4h-6z",
    "alpha-markets": "M5 5v14 M3 10h4v5H3z M12 3v18 M10 7h4v5h-4z M19 6v13 M17 11h4v4h-4z",
    "subnet-guide": "M3 15h5v5H3z M16 15h5v5h-5z M9 3h6v5H9z M12 8v3H5.5v4 M12 11h6.5v4",
    "bittensor-pilot": "M3 5h7v6H3z M14 14h7v6h-7z M7 11v6h7 M11 14l3 3-3 3",
    "review": "M4 4h15v16H4z M7 9l2 2 4-5 M7 16h8",
    "developers": "M8 7l-5 5 5 5 M16 7l5 5-5 5 M14 4l-4 16",
}
def icon(slug):
    return f'<svg viewBox="0 0 24 24" aria-hidden="true" class="glyph"><path d="{ICONS[slug]}"/></svg>'

def heading_id(title):
    return re.sub(r"[\s]+", "-", re.sub(r"[^\w -]", "", title.lower())).strip("-")

def text_of(token):
    return "".join(t.content for t in token.children or [] if t.type in ("text", "code_inline"))

def references(token):
    for child in token.children or []:
        if child.type in ("link_open", "image"):
            attr = "href" if child.type == "link_open" else "src"
            yield child, attr, urlsplit(child.attrGet(attr))


def project_target(path, url):
    if url.scheme in ("https", "http") and url.netloc:
        return None
    if url.scheme or url.netloc or url.query or url.path.startswith("/"):
        raise ValueError(f"Unsupported reference in {path.relative_to(ROOT)}")
    target = (path.parent / unquote(url.path)).resolve() if url.path else path
    if ROOT not in target.parents or any(p.startswith(".") for p in target.relative_to(ROOT).parts):
        raise ValueError(f"References must name public checkout files in {path.relative_to(ROOT)}")
    return target


def reference_id(path):
    relative = path.relative_to(ROOT).as_posix()
    return "ref-" + hashlib.sha256(relative.encode()).hexdigest()[:12]


def collect():
    docs = dict(SOURCE)
    files, checkout = {}, set()
    parsed = {}
    todo = deque(docs)
    while todo:
        page = todo.popleft()
        tokens = READER.parse(page.read_text(encoding="utf-8"))
        parsed[page] = tokens
        for token in tokens:
            for child, attr, url in references(token):
                target = project_target(page, url)
                if target is None:
                    if attr == "src":
                        raise ValueError(f"Embed a local image in {page.name}")
                    continue
                if target in docs or target == SITE / "index.html":
                    continue
                if not target.exists():
                    raise ValueError(f"Missing reference in {page.relative_to(ROOT)}: {url.path}")
                if target.suffix.lower() == ".md" and target.is_file():
                    docs[target] = reference_id(target) + "-" + target.stem + ".html"
                    todo.append(target)
                elif target.is_file() and (page in SOURCE or attr == "src"):
                    if target.suffix in {".svg", ".png"}:
                        files[target] = reference_id(target) + target.suffix
                    elif target.suffix in {".json", ".js", ".ts", ".py", ".rs", ".mjs", ".toml", ".txt", ".sh"} or (not target.suffix and target.read_bytes()[:2] == b"#!"):
                        files[target] = reference_id(target) + "-" + target.stem + ".html"
                    else:
                        checkout.add(target)
                else:
                    checkout.add(target)
    checkout -= docs.keys() | files.keys() | NOTICES.keys()
    return docs, files, checkout, parsed


def render(path, tokens, destinations, checkout, source_anchors):
    title, toc, body, counts = "", [], [], {}
    for index, token in enumerate(tokens):
        if token.type == "heading_open":
            value = text_of(tokens[index + 1])
            key = heading_id(value)
            occurrence = counts.get(key, 0)
            counts[key] = occurrence + 1
            key = key + ("-" + str(occurrence) if occurrence else "")
            token.attrSet("id", key)
            if token.tag == "h1" and not title:
                title = value
            if token.tag == "h2":
                toc.append((key, value))
        if token.type == "inline":
            body.append(text_of(token))
        elif token.type in ("fence", "code_block"):
            body.append(token.content)
        for child, attr, url in references(token):
            target = project_target(path, url)
            if target is None:
                continue
            if target in checkout:
                child.attrSet(attr, "repository.html#" + reference_id(target))
                continue
            fragment = unquote(url.fragment)
            if re.fullmatch(r"L[1-9][0-9]*", fragment):
                source_anchors.setdefault(target, set()).add(int(fragment[1:]))
            if fragment.startswith("L") and fragment[1:].isdigit() and target.suffix == ".md":
                name = reference_id(target) + "-source.html"
            else:
                name = destinations[target] if url.path else ""
            child.attrSet(attr, name + ("#" + quote(fragment, safe="-_") if fragment else ""))
    return title, toc, READER.renderer.render(tokens, READER.options, {}), " ".join(body)

def navbar(active):
    nav = '<a href="index.html" class="home-nav' + (' active' if active == 'index' else '') + '">Documentation home</a>'
    nav += '<a class="nav-litepaper" href="litepaper.html">Litepaper</a>'
    group = None
    for slug, label, section in PAGES:
        if group != section:
            group = section
            nav += f'<p class="nav-group">{escape(group)}</p>'
        nav += f'<a href="{slug}.html" '+('class="active" aria-current="page"' if active == slug else '')+f'>{icon(slug)}{escape(label)}</a>'
    return nav

def frame(slug, title, content, toc=()):
    right = ""
    if toc:
        right = '<aside class="toc"><p>On this page</p>' + "".join(f'<a href="#{escape(i)}">{escape(t)}</a>' for i,t in toc) + '</aside>'
    return f'''<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{escape(title)} · Silt Docs</title>
<link rel="icon" href="silt.svg" type="image/svg+xml"><script src="theme.js?v=2"></script><link rel="stylesheet" href="docs.css?v=2"><script defer src="search-index.js"></script><script defer src="docs.js"></script></head><body>
<a class="skip" href="#main">Skip to content</a><header><a class="brand" href="index.html"><img src="silt.svg" width="33" height="33" alt="">Silt</a><span class="brand-sub">Documentation</span>
<div class="search"><label for="search" class="sr">Search documentation</label><span aria-hidden="true">⌕</span><input id="search" type="search" autocomplete="off" placeholder="Search documentation" aria-controls="results"><kbd>/</kbd><div id="results" hidden></div></div>
<a class="paper" href="litepaper.html">Litepaper</a>
<fieldset class="appearance" id="appearance">
  <legend class="sr-only">Appearance</legend>
  <label class="theme-option" title="Light">
    <input type="radio" name="appearance" value="light" aria-label="Light">
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></svg>
  </label>
  <label class="theme-option" title="Dark">
    <input type="radio" name="appearance" value="dark" aria-label="Dark">
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="M20.8 13.2A8.9 8.9 0 0 1 10.8 3a9 9 0 1 0 10 10.2Z"/></svg>
  </label>
  <label class="theme-option" title="System">
    <input type="radio" name="appearance" value="system" aria-label="System" checked>
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false"><rect x="3" y="4" width="18" height="13" rx="2"/><path d="M12 17v3m-4 0h8"/></svg>
  </label>
</fieldset>
<button id="menu" aria-expanded="false" aria-controls="nav">Menu</button></header>
<div class="layout"><nav id="nav" aria-label="Documentation">{navbar(slug)}</nav><main id="main" tabindex="-1"><div class="crumb"><a href="index.html">Docs</a><span>/</span>{escape(title)}</div>{content}<footer><a href="notices.html">Licenses and notices</a></footer></main>{right}</div></body></html>'''

class PageLinks(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.references = []

    def handle_starttag(self, tag, attrs):
        attributes = dict(attrs)
        if "id" in attributes:
            anchor = attributes["id"]
            if anchor in self.ids:
                raise ValueError(f"Duplicate HTML anchor: {anchor}")
            self.ids.add(anchor)
        for key in ("href", "src"):
            if key in attributes:
                self.references.append(urlsplit(attributes[key]))


def check_site(expected):
    pages = {}
    for name in expected:
        if name.endswith(".html"):
            page = PageLinks()
            page.feed((SITE / name).read_text(encoding="utf-8"))
            pages[name] = page
    count = 0
    for name, page in pages.items():
        for link in page.references:
            if link.scheme in ("http", "https") and link.netloc:
                continue
            target = unquote(link.path) or name
            if link.scheme or link.netloc or target not in expected or not (SITE / target).is_file():
                raise ValueError(f"Unavailable handbook link in {name}: {link.geturl()}")
            if link.fragment and target in pages and unquote(link.fragment) not in pages[target].ids:
                raise ValueError(f"Unavailable handbook heading in {name}: {link.geturl()}")
            count += 1
    return count


def main():
    SITE.mkdir(exist_ok=True)
    copyfile(ROOT / "assets/brand/silt-logo.svg", SITE / "silt.svg")
    copyfile(DOCS / "theme.js", SITE / "theme.js")
    docs, files, checkout, parsed = collect()
    notice_files = {p: name for p, (name, _) in NOTICES.items()}
    links = {**docs, **files, **notice_files, SITE / "index.html": "index.html"}
    for p, filename in notice_files.items():
        copyfile(p, SITE / filename)
    listing = "".join(f'<li><a href="{name}">{label}</a></li>' for name, label in NOTICES.values())
    detail = '<article><h1>Licenses and notices</h1><p>These notices accompany the project documentation and source excerpts in this handbook.</p><ul>' + listing + '</ul></article>'
    (SITE / "notices.html").write_text(frame("notices", "Licenses and notices", detail))
    anchors = {}
    rendered = {p: render(p, parsed[p], links, checkout, anchors) for p in docs}
    entries = []
    for p, filename in docs.items():
        title, toc, body, preview = rendered[p]
        title = title or p.stem
        slug = filename[:-5]
        if p not in SOURCE:
            body = '<p class="source-path">Repository guide · <code>' + escape(p.relative_to(ROOT).as_posix()) + '</code></p>' + body
        (SITE / filename).write_text(frame(slug, title, "<article>" + body + "</article>", toc))
        if p in SOURCE:
            entries.append({"title": title if slug != "litepaper" else "Silt litepaper", "url": filename, "text": preview, "sections": toc})
    sources = {**files, **{p: reference_id(p) + "-source.html" for p in anchors if p.suffix == ".md"}}
    for p, filename in sources.items():
        if p.suffix in {".svg", ".png"}:
            copyfile(p, SITE / filename)
            continue
        source = p.read_text(encoding="utf-8").splitlines()
        if anchors.get(p) and max(anchors[p]) > len(source):
            raise ValueError(f"Invalid source line reference in {p.relative_to(ROOT)}")
        lines = "\n".join(f'<span id="L{n}">{escape(value)}</span>' for n,value in enumerate(source, 1))
        path = escape(p.relative_to(ROOT).as_posix())
        detail = f'<article><p class="source-path">Repository source</p><h1>{escape(p.name)}</h1><p><code>{path}</code></p><pre class="source-code"><code>{lines}</code></pre></article>'
        (SITE / filename).write_text(frame("source", p.name, detail))
    records = "".join(f'<li id="{reference_id(p)}"><code>{escape(p.relative_to(ROOT).as_posix())}</code></li>' for p in sorted(checkout))
    detail = '<article><h1>Files in the Silt checkout</h1><p>Open the highlighted path from the root of your Silt checkout. This index covers the older releases, test fixtures and source files cited by the technical guides. The offline handbook bundles the guides and the current audit’s source references.</p><ul class="checkout-list">' + records + '</ul></article>'
    (SITE / "repository.html").write_text(frame("repository", "Repository files", detail))
    (SITE / "search-index.js").write_text("window.siltDocs = " + json.dumps(entries,ensure_ascii=True) + ";\n")
    cards = [("tokenomics","SILT tokenomics","Follow issuance from the first mining reward through the handoff to staking and the first halving."),
             ("launch","Nodes and mainnet launch","See how mining starts, validators take over and subnets open."),
             ("alpha-markets","The Alpha Market","Choose an alpha/SILT pair, read its order book and place a trade."),
             ("subnet-guide","Subnet participation","Register a subnet, submit work, grade results or back a validator."),
             ("siltcli","Use siltcli","Create an account, mine SILT and check staking rewards from a terminal."),
             ("browser-wallet","Use Silt Wallet","Create or restore an account, stake and trade in the browser.")]
    tiles = ''.join(f'<a class="card" href="{slug}.html">{icon(slug)}<h3>{label}</h3><p>{desc}</p></a>' for slug,label,desc in cards)
    home = '''<section class="hero"><div><h1>Silt documentation</h1><p>Silt is a universal incentive layer for any kind of task. SILT pays for securing the shared chain. Each subnet rewards its contributors in its own alpha token.</p><a class="cta" href="network.html">How Silt works</a></div><div class="strata" aria-hidden="true"></div></section>'''
    home += '<h2 class="section-title">Explore the network</h2><div class="cards">'+tiles+'</div>'
    (SITE / "index.html").write_text(frame("index","Overview",home))
    expected = set(links.values()) | set(sources.values()) | {"notices.html","repository.html","silt.svg","docs.js","docs.css","theme.js","search-index.js","index.html"}
    for f in SITE.iterdir():
        if f.name not in expected and f.is_file() and f.name.startswith("ref-"): f.unlink()
    count = check_site(expected)
    print(f"Built {len(SOURCE)} guides and {len(docs) - len(SOURCE) + len(files)} supporting references. Checked {count} local links and fragments.")

if __name__ == "__main__":
    main()
