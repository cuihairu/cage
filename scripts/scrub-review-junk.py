#!/usr/bin/env python3
"""Scrub junk out of LLM share-page / browser-extracted text, for use before landing docs/review/.

Background: text extracted from share links (chatgpt.com/s/...) often carries
HTML/JSX junk at the tail -- `<Cite refs={[...`, `image_group{...}`,
fragment-marker sections, pandoc escapes (`C\\#`), and `turnNNNsearchNNN`
citation tokens. Once this junk reaches vitepress it blows up the Vue template
compilation (it has already broken the docs-site build once), so a review doc
must pass through here before it is landed.

Usage:
    # scrub to stdout
    scripts/scrub-review-junk.py extract.txt > clean.md
    # write to a file
    scripts/scrub-review-junk.py extract.txt -o docs/review/xxx.md
    # check only (CI / post-landing self-check); exits 1 when junk is found
    scripts/scrub-review-junk.py --check docs/review/xxx.md

Scrub rules (see RULES):
  1. Drop fragment-marker sections (the extractor repeatedly shreds the body;
     that content overlaps the body and is usually truncated).
  2. Drop `=====` separator lines and `<Cite ...>` / `refs={[` / `image_group` lines.
  3. Remove inline `turnNNNsearchNNN` / `turnNNNviewNNN` citation tokens.
  4. Restore pandoc escapes such as `\\#` `\\.` `\\(`.
  5. Collapse consecutive blank lines.

Exit codes: 0 ok; 1 --check found junk; 2 usage/file error.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

# Junk patterns shared by --check and the scrub: (name, regex, description)
RULES: list[tuple[str, re.Pattern[str], str]] = [
    (
        "jsx-cite",
        re.compile(r"</?Cite\b|refs=\{\[|cite:?\s*turn\d+"),
        "JSX <Cite> 组件残渣（vitepress 会当 Vue 模板解析）",
    ),
    (
        "fragment-marker",
        re.compile(r"\[碎片补充\]"),
        "抽取器碎片补充段落标记",
    ),
    (
        "image-group",
        re.compile(r"\bimage_group\b"),
        "图片组占位残渣",
    ),
    (
        "citation-token",
        re.compile(r"\bturn\d+(?:search|view|news|image|img|finance)?\d*\b"),
        "回答内引用 token（turn…search…）",
    ),
    (
        "pandoc-tag-tail",
        re.compile(r"^\s*\]\s*\}\s*/?>\s*$", re.MULTILINE),
        "被截断的 JSX 收尾行 ]}/>",
    ),
    (
        "stray-json-head",
        re.compile(r"^\s*:\d+\}\s*$", re.MULTILINE),
        "抽取首行残渣（如 `:1}`）",
    ),
    (
        "pua-glyph",
        re.compile(r"[\ue000-\uf8ff\ufeff\u200b-\u200f]"),
        "私用区/零宽字符（分享页引用上标被抽成不可见字形）",
    ),
]

# Invisible characters: private-use area (U+E000-U+F8FF citation superscripts), BOM, zero-width family
INVISIBLE = re.compile(r"[\ue000-\uf8ff\ufeff\u200b-\u200f]")

# Whole lines dropped while scrubbing (broader than RULES: tolerates a JSON tail up front)
DROP_LINE = re.compile(
    r"""^\s*(?:
        ={3,}                                # 分隔线
      | \[碎片补充\]                          # 碎片段落标记
      | :\d+\}                               # 首行 JSON 残渣
      | </?Cite\b                            # JSX Cite 起止
      | \]\s*\}\s*/?>                        # JSX 收尾
      | image_group\b                        # 图片组
    )\s*$""",
    re.VERBOSE,
)

INLINE_DROP = [
    # A token is usually followed by one space ("...turnNNNsearchNNN Cage ..."), eat it too
    re.compile(r"\bturn\d+(?:search|view|news|image|img|finance)?\d*\b ?"),
    re.compile(r"\bcite:?\s*turn\d+\w*"),
    re.compile(r"\bimage_group\b\s*[\{\\].*$"),
]

# Pandoc backslash escapes: restore ASCII punctuation only, so legitimate escapes inside code are untouched
UNESCAPE = re.compile(r"\\([#\.\-\(\)\[\]_*+!`])")


def strip_fragments(text: str) -> str:
    """Drop fragment-marker sections: from the marker to the next `=====` or end of file."""
    out: list[str] = []
    skipping = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped == "[碎片补充]":
            skipping = True
            continue
        if skipping:
            if re.fullmatch(r"={3,}", stripped):
                skipping = False
            continue
        out.append(line)
    return "\n".join(out)


def scrub(text: str) -> str:
    text = strip_fragments(text)
    kept: list[str] = []
    for line in text.splitlines():
        line = INVISIBLE.sub("", line)
        if DROP_LINE.match(line):
            continue
        for pat in INLINE_DROP:
            line = pat.sub("", line)
        line = UNESCAPE.sub(r"\1", line)
        line = line.rstrip()
        kept.append(line)
    # Collapse consecutive blank lines
    result: list[str] = []
    for line in kept:
        if line == "" and result and result[-1] == "":
            continue
        result.append(line)
    while result and result[0] == "":
        result.pop(0)
    while result and result[-1] == "":
        result.pop()
    return "\n".join(result) + "\n"


def check(path: Path) -> int:
    text = path.read_text(encoding="utf-8")
    total = 0
    for name, pat, why in RULES:
        hits = list(pat.finditer(text))
        if not hits:
            continue
        total += len(hits)
        lines = sorted({text.count("\n", 0, m.start()) + 1 for m in hits})
        shown = ", ".join(str(n) for n in lines[:8])
        more = "" if len(lines) <= 8 else f" …(+{len(lines) - 8} 行)"
        print(f"[残渣] {path}: {name} x{len(hits)}（{why}）行 {shown}{more}")
    if total:
        print(f"[残渣] {path}: 合计 {total} 处")
        return 1
    print(f"[干净] {path}: 0 处残渣")
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(
        description="清洗分享链抽取文本里的 HTML/JSX 残渣，或检查文档是否干净"
    )
    ap.add_argument("input", help="输入文本；--check 时为待检查文档")
    ap.add_argument("-o", "--output", help="输出路径（默认 stdout）")
    ap.add_argument("--check", action="store_true", help="只检查残渣，不输出")
    args = ap.parse_args(argv)

    path = Path(args.input)
    if not path.is_file():
        print(f"error: 找不到文件 {path}", file=sys.stderr)
        return 2

    if args.check:
        return check(path)

    text = scrub(path.read_text(encoding="utf-8"))
    if args.output:
        Path(args.output).write_text(text, encoding="utf-8")
        print(f"写入 {args.output}（{len(text)} 字符）", file=sys.stderr)
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
