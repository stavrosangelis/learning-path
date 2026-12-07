#!/usr/bin/env python3
"""Copies agent session logs (JSONL) with personal details removed, then checks
the copies. Names to remove come from the command line, never from this file.

    scripts/scrub-logs.py OUT_DIR LOG... [--redact TERM]...

Removed: the home folder (becomes ~), the user name taken from it, emails
(except noreply addresses), account and organization IDs, and every TERM
(case-insensitive). Exits non-zero if any of them is still in a copy.
"""

import argparse
import os
import re
import sys
from pathlib import Path

ALLOWED_EMAILS = {"noreply@anthropic.com"}
EMAIL = re.compile(r"[\w.+-]+@[\w-]+(?:\.[A-Za-z]{2,})+")
# Also matches inside JSON strings, where quotes are escaped.
ACCOUNT_IDS = re.compile(r'(\\?"(?:accountUuid|organizationUuid)\\?"\s*:\s*\\?")[^"\\]+')


def scrubber(home: str, terms: list[str]):
    user = Path(home).name
    names = sorted({user, *terms}, key=len, reverse=True)
    name_rx = re.compile("|".join(re.escape(n) for n in names), re.IGNORECASE)

    def scrub(text: str) -> str:
        text = EMAIL.sub(lambda m: m[0] if m[0] in ALLOWED_EMAILS else "EMAIL", text)
        text = ACCOUNT_IDS.sub(r"\1REDACTED", text)
        text = text.replace(home, "~")
        # Claude Code names project folders after their path, with - for /.
        text = text.replace(home.replace("/", "-"), "~")
        return name_rx.sub("USER", text)

    def leftovers(text: str) -> list[str]:
        found = [m[0] for m in EMAIL.finditer(text) if m[0] not in ALLOWED_EMAILS]
        found += [m[0] for m in name_rx.finditer(text)]
        found += [m[0] for m in ACCOUNT_IDS.finditer(text) if not m[0].endswith("REDACTED")]
        return found

    return scrub, leftovers


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("out_dir", type=Path)
    parser.add_argument("logs", nargs="+", type=Path)
    parser.add_argument("--redact", action="append", default=[], metavar="TERM")
    args = parser.parse_args()

    scrub, leftovers = scrubber(os.path.expanduser("~"), args.redact)
    args.out_dir.mkdir(parents=True, exist_ok=True)
    failed = False
    for log in args.logs:
        # The project folder and the session's first 8 characters: no names.
        name = scrub(log.parent.name).removeprefix("~-") + "-" + log.stem[:8] + ".jsonl"
        out = args.out_dir / name
        with log.open(encoding="utf-8") as src, out.open("w", encoding="utf-8") as dst:
            for line in src:
                dst.write(scrub(line))
        left = leftovers(out.read_text(encoding="utf-8"))
        status = f"{len(left)} left" if left else "clean"
        print(f"{out}: {status}")
        failed |= bool(left)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
