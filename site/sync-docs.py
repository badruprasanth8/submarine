#!/usr/bin/env python3
"""Copy repository docs/ markdown into site/content/docs with Hugo front matter.

The markdown files in docs/ are the single source of truth; this script adapts
them for the static site so documentation never has to be maintained twice.
Run before `hugo build` (the pages workflow does this automatically).
"""

import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
OUT = ROOT / "site" / "content" / "docs"

TITLES = {
    "architecture": "Architecture",
    "backlog": "Product backlog",
    "comparison-krisp": "Comparison with Krisp",
    "compression-fallback": "Compression fallback research",
    "enrollment-modes": "Enrollment modes",
    "execution-providers": "GPU/NPU execution providers",
    "hardware-acceleration": "Hardware acceleration",
    "ip-and-licenses": "IP and license audit",
    "latency-budget": "Latency budget",
    "office-babble": "Loud-office measurements",
    "security-scanning": "Security scanning",
    "validation": "Validation",
    "virtual-devices": "Virtual microphone per platform",
}


def title_for(stem: str, text: str) -> str:
    if stem in TITLES:
        return TITLES[stem]
    heading = re.search(r"^#\s+(.+)$", text, re.MULTILINE)
    if heading:
        return heading.group(1).strip()
    return stem.replace("-", " ").title()


def main() -> None:
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    order = sorted(TITLES)
    for md in sorted(DOCS.glob("*.md")):
        stem = md.stem
        if stem not in TITLES:
            continue
        text = md.read_text()
        weight = order.index(stem) + 1
        front = f"---\ntitle: \"{title_for(stem, text)}\"\nweight: {weight}\n---\n\n"
        # strip the duplicated top-level heading; Hugo renders the title itself
        text = re.sub(r"^#\s+.+\n+", "", text, count=1)
        # rewrite relative links to sibling docs as site-relative links
        text = re.sub(r"\]\((\w[\w-]*)\.md\)", r"](/docs/\1/)", text)
        # rewrite relative asset links to the raw repository location
        text = re.sub(
            r"\]\(assets/",
            "](https://github.com/badruprasanth8/submarine/raw/main/docs/assets/",
            text,
        )
        (OUT / f"{stem}.md").write_text(front + text)

    index = OUT / "_index.md"
    index.write_text(
        "---\ntitle: \"Documentation\"\n---\n\n"
        "Everything is measured. Where a number appears it comes from the "
        "validation harness, not a demo.\n"
    )
    print(f"synced {len(list(OUT.glob('*.md')))} pages")


if __name__ == "__main__":
    main()
