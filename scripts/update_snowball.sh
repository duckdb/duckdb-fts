#!/usr/bin/env bash
# Regenerates the stemmers of the fts_snowball crate from a Snowball git checkout.
# Usage: scripts/update_snowball.sh <snowball-checkout> [crate-dir]
#
# To upgrade: change COMMIT here and in the crate's README.md, run this script, and
# rebase runtime.patch if it no longer applies.
set -euo pipefail
export LC_ALL=C

COMMIT=90a466d2fa23cb6e29a8b8457fb3235cf6cbb90b

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
  sed -n '2,3s/^# //p' "$0" >&2
  exit 2
fi
checkout=$(cd "$1" && pwd)
crate=$(cd "${2:-$(dirname "$0")/../crates/snowball}" && pwd)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Building from the commit itself ignores local changes and leaves the checkout untouched
mkdir "$work/upstream" "$work/snowball" "$work/snowball/algorithms"
git -C "$checkout" archive "$COMMIT" | tar -x -C "$work/upstream"
"${CC:-cc}" -O2 -o "$work/compiler" "$work"/upstream/compiler/*.c

cp "$work"/upstream/rust/src/snowball/{mod,among,snowball_env}.rs "$work/snowball/"
for source in "$work"/upstream/algorithms/*.sbl; do
  name=$(basename "$source" .sbl)
  (cd "$work/upstream" && "$work/compiler" "algorithms/$name.sbl" -rust -o "$work/snowball/algorithms/${name}_stemmer.rs")
done

# The generated code uses the import paths of the 2015 edition
sed -i.orig -E 's/^((pub )?use )snowball::/\1crate::snowball::/' "$work"/snowball/*.rs "$work"/snowball/algorithms/*.rs
find "$work/snowball" -name '*.orig' -delete
patch --quiet --no-backup-if-mismatch -d "$work/snowball" -p1 < "$crate/runtime.patch"

{
  echo "//! Generated from libstemmer/modules.txt by scripts/update_snowball.sh"
  echo
  echo "use crate::snowball::SnowballEnv;"
  echo
  for source in "$work"/snowball/algorithms/*_stemmer.rs; do
    echo "pub mod $(basename "$source" .rs);"
  done

  modules=$(awk '!/^#/ && NF && $2 ~ /(^|,)UTF_8(,|$)/ { print $1, $3 }' "$work/upstream/libstemmer/modules.txt" | sort)
  echo
  echo "pub static NAMES: &[&str] = &["
  awk '{ printf "    \"%s\",\n", $1 }' <<< "$modules"
  echo "];"
  echo
  echo "pub fn find(name: &str) -> Option<fn(&mut SnowballEnv) -> bool> {"
  echo "    let stem: fn(&mut SnowballEnv) -> bool = match name {"
  awk '{ gsub(",", "\" | \"", $2); printf "        \"%s\" => %s_stemmer::stem,\n", $2, $1 }' <<< "$modules"
  echo "        _ => return None,"
  echo "    };"
  echo
  echo "    Some(stem)"
  echo "}"
} > "$work/snowball/algorithms/mod.rs"

rm -rf "$crate/src/snowball"
cp -R "$work/snowball" "$crate/src/snowball"
cp "$work/upstream/COPYING" "$crate/LICENSE"
