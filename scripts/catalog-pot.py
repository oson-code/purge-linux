"""Print a .pot with the catalog's display names and explanations."""
import json, sys

def esc(s):
    return s.replace("\\", "\\\\").replace('"', '\\"')

print('msgid ""\nmsgstr ""\n"Content-Type: text/plain; charset=UTF-8\\n"\n')
seen = set()
for e in json.load(open(sys.argv[1]))["entries"]:
    for s in (e["name"], e["explanation"]):
        if s not in seen:
            seen.add(s)
            print(f'#: catalog.json:{e["key"]}\nmsgid "{esc(s)}"\nmsgstr ""\n')
