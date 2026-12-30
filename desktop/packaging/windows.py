#!/usr/bin/env python3
"""Makes the installer for Windows from the packed folder. Usage: windows.py FOLDER VERSION OUT.exe

It installs for one person, so it asks for no administrator. The uninstaller takes away the files
it put there, by name, and nothing else: scans and settings stay."""
import pathlib, shutil, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
folder, version, out = pathlib.Path(sys.argv[1]).resolve(), sys.argv[2], pathlib.Path(sys.argv[3]).resolve()
files = sorted(p.relative_to(folder) for p in folder.rglob('*') if p.is_file())
folders = sorted({d for f in files for d in f.parents if str(d) != '.'}, reverse=True)
win = lambda p: str(p).replace('/', '\\')
put, take, at = [], [], None
for f in files:
    if f.parent != at:
        at = f.parent
        put.append(f'SetOutPath "$INSTDIR{"" if str(at) == "." else chr(92) + win(at)}"')
    put.append(f'File "{folder / f}"')
    take.append(f'Delete "$INSTDIR\\{win(f)}"')
take += [f'RMDir "$INSTDIR\\{win(d)}"' for d in folders]
size = sum((folder / f).stat().st_size for f in files) // 1024
(here / 'windows-files.nsh').write_text('!macro PutFiles\n' + '\n'.join(put) + '\n!macroend\n!macro un.TakeFiles\n' + '\n'.join(take) + '\n!macroend\n', encoding='utf-8')
makensis = shutil.which('makensis') or r'C:\Program Files (x86)\NSIS\makensis.exe'
flag = '/' if sys.platform == 'win32' else '-'
subprocess.run([makensis, f'{flag}INPUTCHARSET', 'UTF8', f'{flag}V2', f'{flag}DVERSION={version}', f'{flag}DSIZE={size}', f'{flag}DOUT={out}', str(here / 'windows.nsi')], check=True, cwd=here)
print(out, out.stat().st_size)
