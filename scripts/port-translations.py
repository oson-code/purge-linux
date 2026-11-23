"""Fill po/<lang>.po from Purge for Mac's .strings files where the English
text is the same. Usage: port-translations.py <strings-dir> <lang> <mac-lang>"""
import os, re, subprocess, sys

src, lang, mac = sys.argv[1:4]
pat = re.compile(r'^"((?:[^"\\]|\\.)*)"\s*=\s*"((?:[^"\\]|\\.)*)";', re.M)
table = {}
for f in ("Localizable", "Explanations"):
    p = os.path.join(src, f"{mac}-{f}.strings")
    if os.path.exists(p):
        for k, v in pat.findall(open(p, encoding="utf-8").read()):
            table.setdefault(k, v)
# Mac placeholders: "%@" / "%lld" in order. Ours use {name}. Only a template
# with the same number of placeholders is ported, mapped in order.
def port(msgid, mac_text):
    ours = re.findall(r"\{[a-z]+\}", msgid)
    theirs = re.findall(r"%(?:\d+\$)?(?:@|lld|ld|d)", mac_text)
    if len(ours) != len(theirs):
        return None
    out = mac_text
    for o, t in zip(ours, theirs):
        out = out.replace(t, o, 1)
    return out

def mac_key(msgid):
    return re.sub(r"\{[a-z]+\}", "%@", msgid).replace('"', '\\"')

po = f"po/{lang}.po"
if not os.path.exists(po):
    subprocess.run(["msginit", "--no-translator", f"--locale={lang}.UTF-8", "-i", "po/purge.pot", "-o", po], check=True, capture_output=True)
text = open(po, encoding="utf-8").read()
blocks = text.split("\n\n")
filled = total = 0
for i, b in enumerate(blocks):
    m = re.search(r'^msgid "((?:[^"\\]|\\.)*)"\nmsgstr ""$', b, re.M)
    if not m or not m.group(1):
        continue
    total += 1
    k = m.group(1)
    cands = [k, mac_key(k), re.sub(r"\{[a-z]+\}", "%lld", k)]
    for c in cands:
        if c in table:
            v = port(k, table[c]) if c != k else table[c]
            if v is not None:
                blocks[i] = b.replace('msgstr ""', f'msgstr "{v}"', 1)
                filled += 1
            break
open(po, "w", encoding="utf-8").write("\n\n".join(blocks))
print(f"{lang}: {filled}/{total} strings ported")
