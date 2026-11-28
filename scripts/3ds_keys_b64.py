"""Print the built-in 3DS key constant for src/cia3ds/src/builtin_keys.rs.

Reads an ``aes_keys.txt``, takes the ``:AES`` section (the ``:AES`` line up to
the next section line), base64-encodes that UTF-8 text and prints a paste-ready
``pub const AES_KEYS_B64: &str = "...";``. It never writes a file
(``AGENTS.md:94``): capturing stdout is the caller's business.
"""

import argparse
import base64
import sys
from pathlib import Path


def aes_section(text: str) -> list[str]:
    """The lines of the ``:AES`` section, header included, next section excluded."""
    lines = text.splitlines()
    start = None
    for index, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith(":") and stripped[1:].strip().lower() == "aes":
            start = index
            break
    if start is None:
        raise ValueError("no :AES section in the key file")
    end = len(lines)
    for index in range(start + 1, len(lines)):
        if lines[index].strip().startswith(":"):
            end = index
            break
    return lines[start:end]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Print the base64 :AES section constant for src/cia3ds/src/builtin_keys.rs."
    )
    parser.add_argument("keys", type=Path, help="an aes_keys.txt file")
    args = parser.parse_args(argv)
    try:
        lines = aes_section(args.keys.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    encoded = base64.b64encode("\n".join(lines).encode("utf-8")).decode("ascii")
    print(f'pub const AES_KEYS_B64: &str = "{encoded}";')
    return 0


if __name__ == "__main__":
    sys.exit(main())
