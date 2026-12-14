#!/usr/bin/env python3
"""Run qmllint on the plasmoid package and fail on any finding.

Usage: check-qml.py PACKAGE_DIR [IMPORT_PATH...]

qmllint is taken from $QMLLINT, or from PATH. Without IMPORT_PATH arguments
the entries of $QML_IMPORT_PATH are used.

Two kinds of findings describe things qmllint cannot see, and are dropped:
- unqualified access to the i18n family of functions, which Plasma provides
  through the QML context at runtime;
- missing members of Plasmoid.configuration (a KConfigPropertyMap), but only
  for keys declared in contents/config/main.xml.
Every other finding fails the check.

The check also fails unless every Text, Label, Heading and SelectableLabel
sets textFormat to plain text, and every object that sets a tooltip text sets
toolTipTextFormat to plain text, so that daemon data never renders as markup.
"""

import json
import os
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ElementTree
from pathlib import Path

CONTEXT_FUNCTIONS = {
    "i18n", "i18nc", "i18np", "i18ncp",
    "i18nd", "i18ndc", "i18ndp", "i18ndcp",
    "xi18n", "xi18nc", "xi18np", "xi18ncp",
}
KCFG_NAMESPACE = "{http://www.kde.org/standards/kcfg/1.0}"
TEXT_TYPES = {"Text", "Label", "Heading", "SelectableLabel"}
PLAIN_TEXT = {"Text.PlainText", "TextEdit.PlainText"}
TOOLTIP_TEXTS = {"toolTipMainText", "toolTipSubText"}


def config_keys(package: Path) -> set[str]:
    schema = package / "contents" / "config" / "main.xml"
    if not schema.exists():
        return set()
    root = ElementTree.parse(schema).getroot()
    return {entry.get("name", "") for entry in root.iter(f"{KCFG_NAMESPACE}entry")}


def expected(warning: dict, identifier: str, keys: set[str]) -> bool:
    if warning["id"] == "unqualified":
        return identifier in CONTEXT_FUNCTIONS
    if warning["id"] == "missing-property":
        return 'type "KConfigPropertyMap"' in warning["message"] and identifier in keys
    return False


def tokens(source: str):
    """Yield (token, line) pairs: dotted names and single punctuation characters,
    with comments and string literals left out."""
    index, line, length = 0, 1, len(source)
    while index < length:
        char = source[index]
        if char == "\n":
            line += 1
            index += 1
        elif char.isspace():
            index += 1
        elif source.startswith("//", index):
            index = source.find("\n", index)
            index = length if index < 0 else index
        elif source.startswith("/*", index):
            end = source.find("*/", index + 2)
            end = length if end < 0 else end + 2
            line += source.count("\n", index, end)
            index = end
        elif char in "\"'`":
            end = index + 1
            while end < length and source[end] != char:
                end += 2 if source[end] == "\\" else 1
            line += source.count("\n", index, end)
            index = end + 1
        elif char.isalpha() or char == "_":
            end = index
            while end < length and (source[end].isalnum() or source[end] in "_."):
                end += 1
            yield source[index:end], line
            index = end
        else:
            yield char, line
            index += 1


def is_type(token: str) -> bool:
    return token[:1].isalpha() and token.rsplit(".", 1)[-1][:1].isupper()


def plain_text_findings(path: Path) -> list[str]:
    found = list(tokens(path.read_text()))
    objects, problems, depth = [], [], 0
    for position, (token, line) in enumerate(found):
        previous = found[position - 1][0] if position else ""
        if token == "{":
            depth += 1
            if is_type(previous):
                objects.append({"type": previous, "line": line, "depth": depth, "properties": {}})
        elif token == "}":
            if objects and objects[-1]["depth"] == depth:
                problems += object_findings(path, objects.pop())
            depth -= 1
        elif token == ":" and objects and objects[-1]["depth"] == depth and previous[:1].isalpha():
            value = found[position + 1][0] if position + 1 < len(found) else ""
            objects[-1]["properties"].setdefault(previous, value)
    return problems


def object_findings(path: Path, item: dict) -> list[str]:
    properties, problems = item["properties"], []
    where = f"{path}:{item['line']}"
    if item["type"].rsplit(".", 1)[-1] in TEXT_TYPES and properties.get("textFormat") not in PLAIN_TEXT:
        problems.append(f"{where}: {item['type']} must set textFormat: Text.PlainText [plain-text]")
    if TOOLTIP_TEXTS & properties.keys() and properties.get("toolTipTextFormat") not in PLAIN_TEXT:
        problems.append(f"{where}: {item['type']} sets a tooltip text without "
                        "toolTipTextFormat: Text.PlainText [plain-text]")
    return problems


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    qmllint = os.environ.get("QMLLINT", "qmllint")
    package = Path(sys.argv[1])
    import_paths = sys.argv[2:] or [
        path for path in os.environ.get("QML_IMPORT_PATH", "").split(os.pathsep) if path
    ]
    files = sorted(package.rglob("*.qml"))
    if not files:
        print(f"no QML files under {package}", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory() as scratch:
        report_path = Path(scratch) / "qmllint.json"
        command = [qmllint, "--ignore-settings", "--json", str(report_path)]
        for path in import_paths:
            command += ["-I", path]
        command += [str(file) for file in files]
        try:
            subprocess.run(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
        except FileNotFoundError:
            print(f"{qmllint} not found; set QMLLINT or run inside 'nix develop'", file=sys.stderr)
            return 2
        if not report_path.exists():
            print("qmllint produced no report", file=sys.stderr)
            return 1
        report = json.loads(report_path.read_text())

    keys = config_keys(package)
    findings = 0
    for entry in report["files"]:
        source = Path(entry["filename"]).read_text()
        for warning in entry["warnings"]:
            offset, length = warning.get("charOffset", 0), warning.get("length", 0)
            identifier = source[offset:offset + length]
            if expected(warning, identifier, keys):
                continue
            findings += 1
            print(f"{entry['filename']}:{warning['line']}:{warning['column']}: "
                  f"{warning['type']}: {warning['message']} [{warning['id']}]")
    for file in files:
        for problem in plain_text_findings(file):
            findings += 1
            print(problem)
    print(f"qmllint: {len(files)} files, {findings} findings")
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
