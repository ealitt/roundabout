#!/usr/bin/env python3
"""Writes the license notices of every Rust package in the app to one file.
Usage: licenses.py OUT_FILE TARGET..."""
import json, pathlib, subprocess, sys

out, targets = pathlib.Path(sys.argv[1]), sys.argv[2:]
root = pathlib.Path(__file__).resolve().parent.parent
found = {}
for t in targets:
    m = json.loads(subprocess.run(['cargo', 'metadata', '--format-version', '1', '--locked', '--filter-platform', t], cwd=root, check=True, capture_output=True, encoding='utf-8').stdout)
    ours = set(m['workspace_members'])
    nodes = {n['id']: n for n in m['resolve']['nodes']}
    # What ends up in the app: not the packages that only tests use.
    todo, seen = list(ours), set()
    while todo:
        i = todo.pop()
        if i not in seen:
            seen.add(i)
            todo += [d['pkg'] for d in nodes[i]['deps'] if any(k['kind'] != 'dev' for k in d['dep_kinds'])]
    found.update({p['id']: p for p in m['packages'] if p['id'] in seen - ours})

texts, lines, bare = {}, [], []
for p in sorted(found.values(), key=lambda p: (p['name'], p['version'])):
    name = f"{p['name']} {p['version']}"
    lines.append(f"{name}: {p['license'] or 'see its text below'}  {p['repository'] or ''}")
    here = pathlib.Path(p['manifest_path']).parent
    files = [f for f in sorted(here.iterdir()) if f.is_file() and f.name.lower().startswith(('license', 'licence', 'copying', 'notice', 'unlicense', 'copyright'))]
    # The fonts of the window.
    files += sorted((here / 'fonts').glob('*.txt'))
    for f in files:
        texts.setdefault(f.read_text('utf-8', 'replace').strip(), []).append(f'{name} ({f.name})')
    if not files:
        bare.append(f"{name}: {p['license']}, by {', '.join(a.split(' <')[0] for a in p['authors']) or 'its authors'}")
rule = '\n' + '=' * 80 + '\n'
out.write_text('Rust packages in Roundabout for the desktop, each under its own license.\n'
               'The Rust standard library is under MIT or Apache 2.0.\n\n' + '\n'.join(lines)
               + '\n\nThese packages come without a license file; the standard text of the license named applies:\n' + '\n'.join(bare)
               + ''.join(f'{rule}{chr(10).join(who)}{rule}{text}\n' for text, who in texts.items())
               # Work by others inside or behind those packages, which they name without its license text.
               + '\n' + (root / 'packaging/more-licenses.txt').read_text('utf-8'), 'utf-8')
print(len(found), 'packages,', len(texts), 'texts,', len(bare), 'without a file')
