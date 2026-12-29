#!/usr/bin/env python3
"""Generates the Unicode lookup tables of the FTS extension.

Input files, laid out as on https://www.unicode.org/Public/<version>/ucd/:
  classifier (17.0.0):    Scripts.txt DerivedCoreProperties.txt PropList.txt emoji/emoji-data.txt
                          extracted/DerivedGeneralCategory.txt
  normalization (15.1.0): UnicodeData.txt extracted/DerivedGeneralCategory.txt

The versions differ on purpose: persisted indexes were normalized with the data of utf8proc 2.9, which is
Unicode 15.1, while tokens are classified with Unicode 17.
"""

import argparse
from pathlib import Path

CLASSIFIER_VERSION = "17.0.0"
NORMALIZATION_VERSION = "15.1.0"

MARK_CATEGORIES = ["Mc", "Me", "Mn"]

SCRIPT_MASK = 0x03
SCRIPT_HAN = 0x01
SCRIPT_HIRAGANA = 0x02
SCRIPT_KATAKANA = 0x03
ALPHABETIC = 0x04
DECIMAL_NUMBER = 0x08
WHITESPACE = 0x10
PUNCTUATION = 0x20
COMBINING_MARK = 0x40
EMOJI = 0x80


def validate_unicode_version(path, version):
    short_version = ".".join(version.split(".")[:2])
    header = "\n".join(path.read_text(encoding="utf-8").splitlines()[:10])
    if short_version not in header:
        raise ValueError(f"{path} does not contain Unicode {version} data")


def parse_properties(path):
    properties = {}
    for raw_line in path.read_text(encoding="utf-8").splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line:
            continue
        codepoints, property_name = [part.strip() for part in line.split(";", 1)]
        if ".." in codepoints:
            first, last = codepoints.split("..", 1)
        else:
            first = last = codepoints
        properties.setdefault(property_name, []).append((int(first, 16), int(last, 16)))
    return properties


def merge_ranges(ranges):
    result = []
    for first, last in sorted(ranges):
        if result and first <= result[-1][1] + 1:
            result[-1] = (result[-1][0], max(result[-1][1], last))
        else:
            result.append((first, last))
    return result


def combine(properties, names):
    return merge_ranges([item for name in names for item in properties[name]])


def append_range(ranges, first, last, property_mask):
    if ranges and first == ranges[-1][1] + 1 and property_mask == ranges[-1][2]:
        ranges[-1] = (ranges[-1][0], last, property_mask)
    else:
        ranges.append((first, last, property_mask))


def combine_properties(property_ranges):
    events = {}
    for property_mask, ranges in property_ranges:
        for first, last in merge_ranges(ranges):
            events.setdefault(first, []).append(property_mask)
            if last < 0x10FFFF:
                events.setdefault(last + 1, []).append(property_mask)

    ranges = []
    current_mask = 0
    previous = 0
    for codepoint in sorted(events):
        if previous < codepoint and current_mask:
            append_range(ranges, previous, codepoint - 1, current_mask)
        for property_mask in events[codepoint]:
            current_mask ^= property_mask
        previous = codepoint
    if current_mask:
        append_range(ranges, previous, 0x10FFFF, current_mask)
    return ranges


def parse_unicode_data(path):
    """Simple lowercase mappings and canonical decompositions."""
    lowercase = {}
    decompositions = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        fields = line.split(";")
        codepoint = int(fields[0], 16)
        if fields[13]:
            lowercase[codepoint] = int(fields[13], 16)
        if fields[5] and not fields[5].startswith("<"):
            decompositions[codepoint] = [int(part, 16) for part in fields[5].split()]
    return lowercase, decompositions


def check_compositions(decompositions, marks):
    """Normalization composes Hangul only, which holds while every other pair ends in a mark."""
    for codepoint, parts in decompositions.items():
        if len(parts) == 2 and parts[1] not in marks:
            raise ValueError(f"U+{codepoint:04X} composes from a character that is not a mark")


def strip_marks(codepoint, decompositions, marks):
    """The characters left of `codepoint` after decomposing it and dropping the marks."""
    if codepoint in marks:
        return []
    parts = decompositions.get(codepoint)
    if parts is None:
        return [codepoint]
    return [base for part in parts for base in strip_marks(part, decompositions, marks)]


def build_accent_mapping(decompositions, marks):
    """Maps to the base character, or to None for a removed mark."""
    mapping = dict.fromkeys(marks)
    for codepoint in decompositions.keys() - marks:
        bases = strip_marks(codepoint, decompositions, marks)
        if len(bases) != 1:
            raise ValueError(f"U+{codepoint:04X} does not strip to a single character")
        mapping[codepoint] = bases[0]
    return mapping


def build_two_stage(values, value_size):
    """Splits `values` into deduplicated blocks, with the block size that needs the least space."""
    candidates = []
    for shift in range(4, 10):
        size = 1 << shift
        index = []
        blocks = {}
        for start in range(0, len(values), size):
            block = tuple(values[start : start + size])
            block += (0,) * (size - len(block))
            index.append(blocks.setdefault(block, len(blocks)))
        if len(blocks) <= 256:
            flat = [value for block in blocks for value in block]
            candidates.append((len(index) + len(flat) * value_size, shift, index, flat))
    _, shift, index, flat = min(candidates)
    return shift, index, flat


def render_array(name, element_type, values, per_line, render):
    lines = [f"pub(super) static {name}: [{element_type}; {len(values)}] = ["]
    for offset in range(0, len(values), per_line):
        lines.append("    " + ", ".join(render(value) for value in values[offset : offset + per_line]) + ",")
    lines.append("];")
    return lines


def render_char_table(shift, prefix):
    return f"CharTable {{ shift: {shift}, index: &{prefix}_INDEX, blocks: &{prefix}_BLOCKS }}"


def render_properties(ranges):
    values = [0] * (max(last for _, last, _ in ranges) + 1)
    for first, last, property_mask in ranges:
        values[first : last + 1] = [property_mask] * (last - first + 1)
    shift, index, blocks = build_two_stage(values, 1)
    lines = [f"pub(super) const PROPERTIES: CharTable<u8> = {render_char_table(shift, 'PROPERTIES')};"]
    lines += render_array("PROPERTIES_INDEX", "u8", index, 32, str)
    lines += render_array("PROPERTIES_BLOCKS", "u8", blocks, 24, lambda value: f"0x{value:02X}")
    return lines, len(index) + len(blocks)


def render_char_map(name, mapping):
    targets = sorted({target for target in mapping.values() if target is not None})
    entries = {target: position + 1 for position, target in enumerate(targets)}
    entries[None] = 0xFFFF
    values = [0] * (max(mapping) + 1)
    for codepoint, target in mapping.items():
        values[codepoint] = entries[target]
    shift, index, blocks = build_two_stage(values, 2)
    lines = [
        f"pub(super) const {name}: CharMap = CharMap {{",
        f"    entries: {render_char_table(shift, name)},",
        f"    targets: &{name}_TARGETS,",
        "};",
    ]
    lines += render_array(f"{name}_INDEX", "u8", index, 32, str)
    lines += render_array(f"{name}_BLOCKS", "u16", blocks, 16, str)
    lines += render_array(f"{name}_TARGETS", "char", targets, 8, lambda value: f"'\\u{{{value:X}}}'")
    return lines, len(index) + 2 * len(blocks) + 4 * len(targets)


def classifier_ranges(ucd_dir):
    paths = {
        "scripts": ucd_dir / "Scripts.txt",
        "derived_core": ucd_dir / "DerivedCoreProperties.txt",
        "property_list": ucd_dir / "PropList.txt",
        "emoji": ucd_dir / "emoji" / "emoji-data.txt",
        "categories": ucd_dir / "extracted" / "DerivedGeneralCategory.txt",
    }
    for path in paths.values():
        validate_unicode_version(path, CLASSIFIER_VERSION)
    data = {name: parse_properties(path) for name, path in paths.items()}
    scripts, categories = data["scripts"], data["categories"]
    return combine_properties(
        [
            (SCRIPT_HAN, scripts["Han"]),
            (SCRIPT_HIRAGANA, scripts["Hiragana"]),
            (SCRIPT_KATAKANA, scripts["Katakana"]),
            (ALPHABETIC, data["derived_core"]["Alphabetic"]),
            (DECIMAL_NUMBER, categories["Nd"]),
            (WHITESPACE, data["property_list"]["White_Space"]),
            (
                PUNCTUATION,
                combine(categories, ["Pc", "Pd", "Pe", "Pf", "Pi", "Po", "Ps"]),
            ),
            (COMBINING_MARK, combine(categories, MARK_CATEGORIES)),
            (EMOJI, combine(data["emoji"], ["Emoji_Presentation", "Extended_Pictographic"])),
        ]
    )


def normalization_mappings(ucd_dir):
    categories_path = ucd_dir / "extracted" / "DerivedGeneralCategory.txt"
    validate_unicode_version(categories_path, NORMALIZATION_VERSION)
    categories = parse_properties(categories_path)
    marks = {
        codepoint
        for first, last in combine(categories, MARK_CATEGORIES)
        for codepoint in range(first, last + 1)
    }
    lowercase, decompositions = parse_unicode_data(ucd_dir / "UnicodeData.txt")
    check_compositions(decompositions, marks)
    return lowercase, build_accent_mapping(decompositions, marks)


def render_masks():
    masks = {
        "SCRIPT_MASK": SCRIPT_MASK,
        "SCRIPT_HAN": SCRIPT_HAN,
        "SCRIPT_HIRAGANA": SCRIPT_HIRAGANA,
        "SCRIPT_KATAKANA": SCRIPT_KATAKANA,
        "ALPHABETIC": ALPHABETIC,
        "DECIMAL_NUMBER": DECIMAL_NUMBER,
        "WHITESPACE": WHITESPACE,
        "PUNCTUATION": PUNCTUATION,
        "COMBINING_MARK": COMBINING_MARK,
        "EMOJI": EMOJI,
    }
    return [f"pub(super) const {name}: u8 = 0x{value:02X};" for name, value in masks.items()]


def main():
    parser = argparse.ArgumentParser(description="Generate FTS Unicode tables")
    parser.add_argument("classifier_ucd", type=Path, help=f"UCD {CLASSIFIER_VERSION} root")
    parser.add_argument("normalization_ucd", type=Path, help=f"UCD {NORMALIZATION_VERSION} root")
    parser.add_argument("output", type=Path, help="Generated Rust module")
    args = parser.parse_args()

    lowercase, accents = normalization_mappings(args.normalization_ucd)
    properties, properties_size = render_properties(classifier_ranges(args.classifier_ucd))
    lowercase_map, lowercase_size = render_char_map("LOWERCASE", lowercase)
    accent_map, accent_size = render_char_map("WITHOUT_ACCENT", accents)

    lines = [
        "// Generated by scripts/generate_unicode_tables.py.",
        f"// Character properties: Unicode {CLASSIFIER_VERSION}. Normalization: Unicode {NORMALIZATION_VERSION}.",
        "// See https://www.unicode.org/terms_of_use.html.",
        "",
        "use super::{char_map::CharMap, char_table::CharTable};",
        "",
        *render_masks(),
        "",
        *properties,
        "",
        *lowercase_map,
        "",
        *accent_map,
        "",
    ]
    args.output.write_text("\n".join(lines), encoding="utf-8")
    print(f"properties {properties_size} B, lowercase {lowercase_size} B, accents {accent_size} B")


if __name__ == "__main__":
    main()
