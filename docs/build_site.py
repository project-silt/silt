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
from urllib.parse import quote, unquote, urlsplit

from markdown_it import MarkdownIt

NETWORK_HOME = "https://siltnetwork.org/"
DOCS = Path(__file__).resolve().parent
ROOT = DOCS.parent
SITE = DOCS / "site"
ARCHIVE = "The first Silt chain"  # built and searchable, but not in the sidebar or home cards; linked once from the footer
PAGES = [
    ("why-silt", "Why Silt", "Understand Silt"),
    ("network", "How Silt works", "Understand Silt"),
    ("tokenomics", "SILT supply", "Understand Silt"),
    ("silt-consensus", "Consensus", "Understand Silt"),
    ("roadmap", "The plan", "Understand Silt"),
    ("stake-day-1", "Staking", "Take part"),
    ("launch", "Run a node", "Take part"),
    ("become-validator", "Become a validator candidate", "Take part"),
    ("fees", "Fees", "Use Silt"),
    ("browser-wallet", "Browser wallet", "Use Silt"),
    ("wallet-privacy", "Wallet privacy", "Use Silt"),
    ("siltcli", "siltcli", "Use Silt"),
    ("siltcli-reference", "siltcli command reference", "Use Silt"),
    ("alpha-markets", "Alpha Market", "Use Silt"),
    ("subnet-guide", "Subnet participants", "Build"),
    ("bittensor-pilot", "Bring a Bittensor subnet", "Build"),
    ("developers", "RPC & extrinsics", "Build"),
    ("exchange-integration", "Exchange integration", "Build"),
    ("address-formats", "Address formats", "Build"),
    ("governance", "Governance", "Trust and governance"),
    ("network-upgrades", "Network upgrades", "Trust and governance"),
    ("after-sudo", "After sudo ends", "Trust and governance"),
    ("security", "Security model", "Trust and governance"),
    ("post-quantum", "What is post-quantum", "Trust and governance"),
    ("review", "Audit & readiness", "Trust and governance"),
    ("archive-v1", "The first Silt chain", "The first Silt chain"),
    ("join", "How mining worked (archive)", "The first Silt chain"),
    ("archive-v47-node", "Node notes (v47)", "The first Silt chain"),
    ("archive-siltcli", "siltcli for Silt v1", "The first Silt chain"),
    ("archive-plan", "The v1 to v2 plan", "The first Silt chain"),
    ("archive-technical", "v1 chain technical notes", "The first Silt chain"),
    ("archive-founding", "The founding software", "The first Silt chain"),
]
# Public guides describe current behavior directly. Put Silt release comparisons
# and pinned reproduction commands in the audit record or linked archives.
ARCHIVE_SLUGS = {slug for slug, _, section in PAGES if section == ARCHIVE}
SOURCE = {DOCS / (slug + ".md"): slug + ".html" for slug, _, _ in PAGES}
SOURCE[ROOT / "OVERVIEW.md"] = "litepaper.html"
# GOVERNANCE.md lives at the repository root, so GitHub shows it with the project.
del SOURCE[DOCS / "governance.md"]
SOURCE[ROOT / "GOVERNANCE.md"] = "governance.html"
READER = MarkdownIt("commonmark", {"html": False}).enable("table")
NOTICES = {
    ROOT / "LICENSE": ("silt-license.txt", "Silt license"),
    ROOT / "NOTICE": ("silt-notices.txt", "Silt notices"),
    ROOT / "tools/silt-wallet/LICENSE": ("wallet-license.txt", "Wallet fork license"),
    ROOT / "tools/silt-wallet/SILT-NOTICE": ("wallet-notices.txt", "Wallet fork attribution"),
}
ICONS = {
    "join": "M3 12h13m-5-5 5 5-5 5 M17 4h4v16h-4",
    "roadmap": "M4 4v16 M4 5h12l-2 3 2 3H4 M8 20h12",
    "network-upgrades": "M12 4v12 M7 9l5-5 5 5 M5 20h14",
    "why-silt": "M12 3l2.6 5.6 6.1.7-4.5 4.2 1.2 6L12 16.5 6.6 19.5l1.2-6L3.3 9.3l6.1-.7z",
    "network": "M3 18h5l5-5h8 M3 13h5l5-5h8 M3 8h5l5-5h8",
    "launch": "M4 16l6-6 4 4 6-9 M15 5h5v5",
    "become-validator": "M12 3l8 4v5c0 5-3.5 8-8 9-4.5-1-8-4-8-9V7z M9 12l2 2 4-4",
    "tokenomics": "M3 5h5v5h6v4h7 M3 19h18",
    "archive-siltcli": "M3 5h18v14H3z M6 9l3 3-3 3 M12 15h5",
    "siltcli": "M3 5h18v14H3z M6 9l3 3-3 3 M12 15h5",
    "siltcli-reference": "M3 5h18v14H3z M6 9l3 3-3 3 M12 15h5",
    "browser-wallet": "M4 6h15v4 M3 8h17v12H3z M15 12h6v4h-6z",
    "wallet-privacy": "M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z",
    "stake-day-1": "M4 20h16 M7 16V9 M12 16V5 M17 16v-4",
    "alpha-markets": "M5 5v14 M3 10h4v5H3z M12 3v18 M10 7h4v5h-4z M19 6v13 M17 11h4v4h-4z",
    "subnet-guide": "M3 15h5v5H3z M16 15h5v5h-5z M9 3h6v5H9z M12 8v3H5.5v4 M12 11h6.5v4",
    "bittensor-pilot": "M3 5h7v6H3z M14 14h7v6h-7z M7 11v6h7 M11 14l3 3-3 3",
    "governance": "M3 21h18 M5 21V10 M19 21V10 M9 21v-7 M15 21v-7 M2 10l10-7 10 7z",
    "security": "M12 3l8 3v6c0 4.5-3.4 8.2-8 9-4.6-.8-8-4.5-8-9V6z M8.5 12l2.5 2.5 4.5-5",
    "review": "M4 4h15v16H4z M7 9l2 2 4-5 M7 16h8",
    "archive-v1": "M3 5h18v4H3z M5 9v10h14V9 M9 13h6",
    "archive-v47-node": "M3 5h18v4H3z M5 9v10h14V9 M9 13h6",
    "archive-founding": "M3 5h18v4H3z M5 9v10h14V9 M9 13h6",
    "archive-technical": "M3 5h18v4H3z M5 9v10h14V9 M9 13h6",
    "archive-plan": "M3 5h18v4H3z M5 9v10h14V9 M9 13h6",
    "developers": "M8 7l-5 5 5 5 M16 7l5 5-5 5 M14 4l-4 16",
    "exchange-integration": "M4 8h14l-3-3 M20 16H6l3 3",
    "address-formats": "M8 7l-5 5 5 5 M16 7l5 5-5 5 M14 4l-4 16",
    "fees": "M5 3h14v18l-3-2-2 2-2-2-2 2-2-2-3 2z M9 8h6 M9 12h6",
    "after-sudo": "M12 4v9 M8 9l4 4 4-4 M5 20h14 M5 16h14",
    "post-quantum": "M6 11h12v9H6z M9 11V8a3 3 0 0 1 6 0v3 M12 14v3",
}
def icon(slug):
    return f'<svg viewBox="0 0 24 24" aria-hidden="true" class="glyph"><path d="{ICONS["network" if slug == "silt-consensus" else slug]}"/></svg>'

def heading_id(title):
    return re.sub(r"[\s]+", "-", re.sub(r"[^\w -]", "", title.lower())).strip("-")

def text_of(token):
    return "".join(t.content for t in token.children or [] if t.type in ("text", "code_inline"))

def references(token):
    for child in token.children or []:
        if child.type in ("link_open", "image"):
            attr = "href" if child.type == "link_open" else "src"
            yield child, attr, urlsplit(child.attrGet(attr))


def external_web_link(url):
    return url.scheme in ("http", "https") and url.hostname not in ("siltnetwork.org", "www.siltnetwork.org")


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


def source_url(relative, ref="main", wallet_ref="main"):
    wallet = Path("tools/silt-wallet")
    repository, branch, path = "silt", ref, relative
    if relative == wallet or wallet in relative.parents:
        repository, branch, path = "wallet", wallet_ref, relative.relative_to(wallet)
    base = f"https://github.com/project-silt/{repository}"
    if path == Path("."):
        return base + "/tree/" + branch
    kind = "tree" if (ROOT / relative).is_dir() else "blob"
    return f"{base}/{kind}/{branch}/{quote(path.as_posix())}"


def collect():
    guides = dict(SOURCE)
    media, checkout, parsed = {}, set(), {}
    for page in guides:
        tokens = READER.parse(page.read_text(encoding="utf-8"))
        parsed[page] = tokens
        for token in tokens:
            for child, attr, url in references(token):
                target = project_target(page, url)
                if target is None:
                    if attr == "src":
                        raise ValueError(f"Embed a local image in {page.name}")
                    continue
                if target in guides or target == SITE / "index.html" or target in NOTICES:
                    continue
                if not target.exists():
                    raise ValueError(f"Missing reference in {page.relative_to(ROOT)}: {url.path}")
                if attr == "src":
                    if target.suffix not in {".svg", ".png"}:
                        raise ValueError(f"Unsupported image in {page.name}")
                    media[target] = reference_id(target) + target.suffix
                else:
                    checkout.add(target)
    return guides, media, checkout, parsed


def keep_published_links():
    # Bookmarks to technical evidence keep pointing to the material originally published.
    previous = json.loads((DOCS / "published-references.json").read_text())
    targets = {name: source_url(Path(relative), snapshot["chain"], snapshot["wallet"])
               for snapshot in previous for name, relative in snapshot["references"].items()}
    for alias in ("audit-protocol", "audit-clients", "audit-reference"):
        targets[alias + ".html"] = "review.html"
    for name, url in targets.items():
        if not re.fullmatch(r"(?:ref-[a-zA-Z0-9_-]+|audit-(?:protocol|clients|reference))\.html", name):
            raise ValueError(f"Invalid handbook permalink: {name}")
        safe_url = escape(url, quote=True)
        attrs = ' target="_blank" rel="noopener" aria-description="Opens in a new tab"' if external_web_link(urlsplit(url)) else ""
        page = (f'<!doctype html><html lang="en"><meta charset="utf-8"><title>Silt documentation</title>'
                f'<link rel="icon" href="https://siltnetwork.org/assets/favicon.svg" type="image/svg+xml"><link rel="icon" href="https://siltnetwork.org/assets/favicon.ico" sizes="48x48"><link rel="icon" href="https://siltnetwork.org/assets/favicon-32.png" type="image/png" sizes="32x32"><link rel="icon" href="https://siltnetwork.org/assets/favicon-16.png" type="image/png" sizes="16x16"><link rel="apple-touch-icon" href="https://siltnetwork.org/assets/apple-touch-icon.png">'
                f'<meta http-equiv="refresh" content="0;url={safe_url}"><p><a href="{safe_url}"{attrs}>'
                f'Open the referenced Silt document</a></p>'
                f'<script>location.replace({json.dumps(url)} + location.hash)</script></html>')
        (SITE / name).write_text(page)
    return set(targets)


def render(path, tokens, destinations, checkout):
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
            if path == DOCS / "archive-siltcli.md" and "./project_silt_cli-*" in token.content:
                token.attrSet("id", "mac-cli-install")
        for child, attr, url in references(token):
            if path == DOCS / "archive-siltcli.md" and url.path == "/project-silt/silt/releases" and url.query:
                child.attrSet("id", "mac-cli-release")
            target = project_target(path, url)
            if target is not None:
                fragment = unquote(url.fragment)
                if target in checkout or (target in SOURCE and re.fullmatch(r"L[1-9][0-9]*", fragment)):
                    name = source_url(target.relative_to(ROOT))
                else:
                    name = destinations[target] if url.path else ""
                child.attrSet(attr, name + ("#" + quote(fragment, safe="-_") if fragment else ""))
            if attr == "href" and external_web_link(urlsplit(child.attrGet(attr))):
                child.attrSet("target", "_blank")
                child.attrSet("rel", "noopener")
                child.attrSet("aria-description", "Opens in a new tab")
    return title, toc, READER.renderer.render(tokens, READER.options, {}), " ".join(body)

# One shared picture of the launch plan: mining, the v47 switch, the end of mining, staking.
STAGES = [
    ("mine", "Block 0", "Mining", "Anyone could mine SILT with a CPU.", "Dec 4"),
    ("v47", "Block 300,000", "v47 rules", "Nodes moved to the v47 rules.", "Around Dec 15"),
    ("end", "Block 400,000", "Mining ended", "About 100,000 SILT mined in total.", "Dec 19"),
    ("v2", "Block 400,001", "Staking", "Staking (NPoS) secures the chain.", "Dec 19"),
]

def timeline():
    steps = "".join(
        f'<li class="tl-{key}"><span class="tl-dot" aria-hidden="true"></span><span class="tl-when">{escape(when)}</span>'
        f'<strong>{escape(name)}</strong><span class="tl-note">{escape(note)}</span><span class="tl-date">{escape(date)}</span></li>'
        for key, when, name, note, date in STAGES)
    return f'<figure class="timeline"><figcaption class="sr">Silt launch timeline</figcaption><ol>{steps}</ol></figure>'

def navbar(active):
    nav = '<a href="index.html" class="home-nav' + (' active' if active == 'index' else '') + '">Documentation home</a>'
    nav += '<a class="nav-litepaper" href="litepaper.html">Litepaper</a>'
    group = None
    for slug, label, section in PAGES:
        if section == ARCHIVE:
            continue
        if group != section:
            group = section
            nav += f'<p class="nav-group">{escape(group)}</p>'
        nav += f'<a href="{slug}.html" '+('class="active" aria-current="page"' if active == slug else '')+f'>{icon(slug)}{escape(label)}</a>'
    return nav

def pager_link(kind, slug, label, direction=None):
    if kind == "prev":
        return f'<a class="pager-prev" href="{slug}.html"><span class="pager-dir"><span aria-hidden="true">←</span> Previous</span><span class="pager-title">{escape(label)}</span></a>'
    return f'<a class="pager-next" href="{slug}.html"><span class="pager-dir">{direction or "Next"} <span aria-hidden="true">→</span></span><span class="pager-title">{escape(label)}</span></a>'

def main_order():
    # The reading order: the sidebar pages, with the litepaper after Why Silt and the two reference pages at the end.
    order = [(s, l) for s, l, sec in PAGES if sec != ARCHIVE]
    order.insert(1, ("litepaper", "Litepaper"))
    order += [("repository", "Repository files"), ("notices", "Licenses and notices")]
    return order

def archive_order():
    # Own chain inside the archive. The archive index is the hub: the first page's Previous and the last page's Next go back to it.
    index = next((s, l) for s, l, sec in PAGES if sec == ARCHIVE and s == "archive-v1")
    chain = [(s, l) for s, l, sec in PAGES if sec == ARCHIVE and s != "archive-v1"]
    return index, chain

def pager(slug):
    if slug == "index":
        return '<nav class="pager" aria-label="Previous and next page">' + pager_link("next", "why-silt", "Why Silt", "Start reading") + '</nav>'
    index, chain = archive_order()
    names = [s for s, _ in chain]
    if slug in names:
        i = names.index(slug)
        prev = chain[i - 1] if i > 0 else index
        nxt = chain[i + 1] if i < len(chain) - 1 else index
        return '<nav class="pager" aria-label="Previous and next page">' + pager_link("prev", *prev) + pager_link("next", *nxt) + '</nav>'
    order = main_order()
    names = [s for s, _ in order]
    if slug not in names:
        return ""
    i = names.index(slug)
    out = '<nav class="pager" aria-label="Previous and next page">'
    if i > 0:
        out += pager_link("prev", *order[i - 1])
    if i < len(order) - 1:
        out += pager_link("next", *order[i + 1])
    return out + '</nav>'

def frame(slug, title, content, toc=()):
    right = ""
    if toc:
        right = '<aside class="toc"><p>On this page</p>' + "".join(f'<a href="#{escape(i)}">{escape(t)}</a>' for i,t in toc) + '</aside>'
    return f'''<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{escape(title)} · Silt Docs</title>
<link rel="icon" href="https://siltnetwork.org/assets/favicon.svg" type="image/svg+xml"><link rel="icon" href="https://siltnetwork.org/assets/favicon.ico" sizes="48x48"><link rel="icon" href="https://siltnetwork.org/assets/favicon-32.png" type="image/png" sizes="32x32"><link rel="icon" href="https://siltnetwork.org/assets/favicon-16.png" type="image/png" sizes="16x16"><link rel="apple-touch-icon" href="https://siltnetwork.org/assets/apple-touch-icon.png"><script src="theme.js?v=3"></script><link rel="stylesheet" href="docs.css?v=14"><script defer src="search-index.js"></script><script defer src="docs.js?v=2"></script></head><body>
<a class="skip" href="#main">Skip to content</a><header><a class="brand" href="{NETWORK_HOME}" aria-label="Silt homepage"><img src="silt.svg" width="33" height="33" alt="">Silt</a><span class="brand-sub">Documentation</span>
<div class="search"><label for="search" class="sr">Search documentation</label><span aria-hidden="true">⌕</span><input id="search" type="search" autocomplete="off" placeholder="Search documentation" aria-controls="results"><kbd>/</kbd><span id="search-status" class="sr" role="status"></span><div id="results" hidden></div></div>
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
<div class="layout"><nav id="nav" aria-label="Documentation">{navbar(slug)}</nav><main id="main" tabindex="-1"><div class="crumb"><a href="{NETWORK_HOME}">Silt homepage</a><span aria-hidden="true">/</span><a href="index.html">Docs</a><span class="crumb-here"><span aria-hidden="true">/</span>{escape(title)}</span></div>{content}{pager(slug)}<footer><a href="notices.html">Licenses and notices</a> · <a href="archive-v1.html">The first Silt chain</a> · <a href="https://x.com/siltnetwork" target="_blank" rel="noopener">X</a> · <a href="https://github.com/project-silt" target="_blank" rel="noopener">GitHub</a></footer></main>{right}</div></body></html>'''

class PageLinks(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.references = []

    def handle_starttag(self, tag, attrs):
        attributes = dict(attrs)
        if tag == "a" and "href" in attributes:
            href = attributes["href"]
            if external_web_link(urlsplit(href)):
                if attributes.get("target") != "_blank" or "noopener" not in attributes.get("rel", "").split():
                    raise ValueError(f"External link must open in a new tab: {href}")
            elif attributes.get("target", "_self") != "_self":
                raise ValueError(f"Internal link must stay in the same tab: {href}")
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
    copyfile(ROOT / "assets/brand/silt-mark-estuary.svg", SITE / "silt.svg")
    copyfile(DOCS / "theme.js", SITE / "theme.js")
    copyfile(DOCS / "llms.txt", SITE / "llms.txt")
    docs, files, checkout, parsed = collect()
    notice_files = {p: name for p, (name, _) in NOTICES.items()}
    links = {**docs, **files, **notice_files, SITE / "index.html": "index.html"}
    for p, filename in notice_files.items():
        copyfile(p, SITE / filename)
    listing = "".join(f'<li><a href="{name}">{label}</a></li>' for name, label in NOTICES.values())
    detail = '<article><h1>Licenses and notices</h1><p>These notices accompany the project documentation.</p><ul>' + listing + '</ul></article>'
    (SITE / "notices.html").write_text(frame("notices", "Licenses and notices", detail))
    entries = []
    for p, filename in docs.items():
        title, toc, body, preview = render(p, parsed[p], links, checkout)
        title = title or p.stem
        slug = filename[:-5]
        if slug == "roadmap":
            body = body.replace('<h2 id="timeline">Timeline</h2>', '<h2 id="timeline">Timeline</h2>' + timeline(), 1)
        (SITE / filename).write_text(frame(slug, title, "<article>" + body + "</article>", toc))
        entries.append({"title": ("Archive: " + title.removeprefix("Archive: ") if filename[:-5] in ARCHIVE_SLUGS else title) if slug != "litepaper" else "Silt litepaper", "url": filename, "text": preview, "sections": toc})
    for p, filename in files.items():
        copyfile(p, SITE / filename)
    records = "".join(f'<li id="{reference_id(p)}"><code>{escape(p.relative_to(ROOT).as_posix())}</code></li>' for p in sorted(checkout))
    detail = '<article><h1>Source files</h1><p>Paths are relative to the chain checkout. Each guide links directly to its sources on GitHub.</p><ul class="checkout-list">' + records + '</ul></article>'
    (SITE / "repository.html").write_text(frame("repository", "Repository files", detail))
    (SITE / "search-index.js").write_text("window.siltDocs = " + json.dumps(entries,ensure_ascii=True) + ";\n")
    cards = {
        "why-silt": ("Why Silt", "How Silt grew from Bittensor's idea, and what it does differently."),
        "network": ("How Silt works", "Order books instead of pools, permanent subnets, nominated staking, and post-quantum accounts."),
        "tokenomics": ("SILT supply", "21M cap, halvings by block height, burns and how stakers are paid."),
        "silt-consensus": ("Consensus", "Nominated proof of stake modeled on Polkadot: chain validators, nominators, elections and rewards."),
        "roadmap": ("The plan", "What Silt is, what is built and what is still being built."),
        "join": ("How mining worked", "How SILT was mined on the first Silt chain, which ended at block 400,000."),
        "archive-v1": ("The first Silt chain", "Mining, node notes, the founding command-line tool and Wallet 3 for the first Silt chain."),
        "archive-v47-node": ("Node notes (v47)", "What a v47 node did at each height, upgrades, checkpoints and how upgrades were approved."),
        "launch": ("Run a node", "Run an observer, RPC node or chain validator."),
        "become-validator": ("Become a validator candidate", "The steps to put yourself forward as a chain validator, and what to do while you wait."),
        "siltcli": ("siltcli", "The Silt command line: install, check, and the everyday jobs for wallets, staking, subnets and the order book."),
        "siltcli-reference": ("siltcli command reference", "Every siltcli command and option, generated from the release."),
        "browser-wallet": ("Use Silt Wallet", "Create or restore an account, stake and trade in the browser."),
        "wallet-privacy": ("Wallet privacy", "What Silt Wallet stores, what it sends, and to whom."),
        "fees": ("Fees", "What common actions cost, which deposits you get back, and what is free."),
        "stake-day-1": ("Staking", "Install the wallet and get SILT."),
        "archive-siltcli": ("siltcli for Silt v1", "The founding command-line tool for the v1 chain. A tool for Silt is being built."),
        "alpha-markets": ("The Alpha Market", "How bids, asks and trades work in the built-in order book."),
        "subnet-guide": ("Subnet participation", "How subnets work: the roles, rewards and registration."),
        "bittensor-pilot": ("Bring a Bittensor subnet", "What to keep and what to replace when porting a subnet to Silt."),
        "developers": ("RPC & extrinsics", "Public RPC endpoints, the Silt runtime API, signing, and moving code from the Bittensor SDK."),
        "exchange-integration": ("Exchange integration", "List SILT on Silt: nodes, addresses, deposits on finality and withdrawals."),
        "address-formats": ("Address formats", "The one Silt address format, the silt_ string the code can produce, and the check that stays."),
        "governance": ("Who controls Silt?", "Steward keys switch off after about 90 days. Then every change is a release operators choose to install."),
        "network-upgrades": ("Network upgrades", "Planned and past runtime upgrades: what changes and whether you need to do anything."),
        "after-sudo": ("After sudo ends", "How Silt can still change once the steward key is gone, and who decides."),
        "security": ("Security model", "Every anti-exploit protection with its reason, and what you still have to trust."),
        "post-quantum": ("What is post-quantum", "What resists a quantum computer on Silt today, and what does not yet."),
        "review": ("Audit & readiness", "What has been checked and what is still open."),
    }
    tiles, group = "", None
    for slug, _, section in PAGES:
        if section == ARCHIVE:
            continue
        if section != group:
            tiles += ("</div>" if group else "") + f'<h3 class="card-group">{escape(section)}</h3><div class="cards">'
            group = section
        label, desc = cards[slug]
        tiles += f'<a class="card" href="{slug}.html">{icon(slug)}<h3>{label}</h3><p>{desc}</p></a>'
    tiles += "</div>"
    home = '''<p class="notice">You can also try everything on the <a href="https://testnet.siltapp.io" target="_blank" rel="noopener">testnet</a>.</p><section class="hero"><div><h1>Silt documentation</h1><p>Silt pays people, in digital tokens, for useful work that a program or a person can check. Anyone can start a subnet, score its miners as a validator, stake SILT behind one, or trade subnet tokens in the built-in Alpha Market.</p><a class="cta" href="https://siltnetwork.org/getting-started.html#wallets">Get the wallet</a> <a class="cta" href="network.html">How Silt works</a> <a class="cta" href="subnet-guide.html">Build a subnet</a></div><div class="strata" aria-hidden="true"></div></section>'''
    ai_note = ('<h2 class="section-title">Use an AI agent</h2><p>FYI: you can have an AI coding agent, such as '
             '<a href="https://claude.com/claude-code" target="_blank" rel="noopener">Claude Code</a>, work through these guides with you. It can run the commands, '
             'read the output and fix problems as they come up. Point it at <a href="llms.txt">llms.txt</a> first.</p>'
             '<p><strong>Never paste a seed phrase, password or key file into an agent</strong>, or into any chat. When a step asks for a '
             'password, type it yourself at the prompt in your own terminal. An agent never needs your secrets to help, and anything '
             'you paste can be stored or logged.</p>')
    home += '<h2 class="section-title">Explore the docs</h2>'+tiles+ai_note
    (SITE / "index.html").write_text(frame("index","Overview",home))
    expected = set(links.values()) | {"llms.txt", "notices.html","repository.html","silt.svg","docs.js","mac-cli-release.js","docs.css","theme.js","search-index.js","index.html"}
    expected.update(keep_published_links())
    for f in SITE.iterdir():
        if f.name not in expected and f.is_file() and f.name.startswith("ref-"): f.unlink()
    count = check_site(expected)
    print(f"Built {len(SOURCE)} guides with {len(checkout)} repository references. Checked {count} local links and fragments.")

if __name__ == "__main__":
    main()
