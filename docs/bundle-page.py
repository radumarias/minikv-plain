#!/usr/bin/env python3
"""Puts the page in this folder into one file that needs no server: target/page.html.

    docs/bundle-page.py [out]

Styles, scripts, data and the library go inside. Only the renderer of the diagrams still comes from
cdn.jsdelivr.net. Without it the diagrams are shown as text. Anything this script doesn't expect stops it.
"""
import re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
LIBRARY = "vendor/mermaid-actions/mermaid-actions.js"
read = lambda name: (DOCS / name).read_text()


def once(pattern, new, text, what):
    text, n = re.subn(pattern, lambda _: new, text, flags=re.M)
    if n != 1:
        sys.exit(f"expected {what} once, found it {n} times")
    return text


def in_script(code):
    """Nothing inside may end the script element. In the data these signs only stand in strings."""
    if re.search(r"</script|<!--", code, re.I):
        sys.exit("a script contains text that would end it early")
    return code


def main():
    names = re.search(r"^import \{([^}]*)\} from '\./" + re.escape(LIBRARY) + "';$", read("page.js"), re.M)
    if not names:
        sys.exit("page.js doesn't import the library in the way this script knows")
    # The library in a function of its own, so that its names and the page's can't meet.
    exported = re.search(r"^export \{([^}]*)\};\s*\Z", read(LIBRARY), re.M)
    library = once(r"^export \{[^}]*\};\s*\Z", f"return {{{exported.group(1)}}};\n", read(LIBRARY), "the library's export")
    page = once(r"^import \{[^}]*\} from '[^']*';$", f"const {{{names.group(1).replace(' as ', ': ')}}} = library;", read("page.js"), "the import in page.js")
    script = in_script(f"const library = (() => {{\n{library}}})();\n{page}")
    data = in_script(read("data.js").replace("</", "<\\/").replace("<!--", "<\\!--"))

    html = read("index.html")
    for css in ("vendor/mermaid-actions/mermaid-actions.css", "page.css"):
        html = once(f'^<link rel="stylesheet" href="{re.escape(css)}">$', f"<style>\n{read(css)}</style>", html, css)
    html = once(r'^<script src="data\.js"></script>$', f"<script>\n{data}</script>", html, "data.js")
    html = once(r'^<script type="module" src="page\.js"></script>$', f'<script type="module">\n{script}</script>', html, "page.js")
    left = [u for u in re.findall(r'(?:src|href)="([^"]*)"', html) if not re.match(r"https://|#|data:,", u)]
    if left:
        sys.exit(f"still needs other files: {left}")
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target/page.html"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(html)
    print(f"{out}, {len(html.encode()) // 1024} KB")


main()
