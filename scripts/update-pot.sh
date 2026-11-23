#!/bin/sh
# Collect every tr()/trn() string and the catalog's names and explanations
# into po/purge.pot, then merge it into each po/<lang>.po.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
find crates -name '*.rs' | sort > /tmp/purge-potfiles.$$
xgettext --from-code=UTF-8 --language=C --keyword=tr --keyword=trn:1,2 --add-comments=TRANSLATORS \
  --package-name=purge --files-from=/tmp/purge-potfiles.$$ -o po/code.pot
rm -f /tmp/purge-potfiles.$$
python3 -I scripts/catalog-pot.py crates/purge-core/data/catalog.json > po/catalog.pot
msgcat --use-first po/code.pot po/catalog.pot -o po/purge.pot
rm -f po/code.pot po/catalog.pot
for po in po/*.po; do
  [ -f "$po" ] && msgmerge --quiet --update --backup=none "$po" po/purge.pot
done
