#!/usr/bin/env python3
"""Gathers what a release needs besides our own programs: ONNX Runtime from PyPI and SAM 2.1
from public/models. FFmpeg is put in place by the workflow. Usage: collect.py OUT_DIR"""
import io, pathlib, platform, shutil, subprocess, sys, tempfile, zipfile

here = pathlib.Path(__file__).resolve().parent
root = here.parent.parent
out = pathlib.Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
system = platform.system()
# The last version whose wheels still cover Intel Macs. The DirectML one also brings DirectML.dll.
package, version = ('onnxruntime-directml', '1.23.0') if system == 'Windows' else ('onnxruntime', '1.23.2')


def fetch(*which):
    """The files inside the wheel, by name."""
    with tempfile.TemporaryDirectory() as t:
        subprocess.run([sys.executable, '-m', 'pip', 'download', '--no-deps', '--only-binary=:all:', '-d', t, *which, f'{package}=={version}'], check=True)
        # Read whole and closed, or Windows can't delete the folder.
        return zipfile.ZipFile(io.BytesIO(next(pathlib.Path(t).glob('*.whl')).read_bytes()))


if system == 'Darwin':
    # One library for both kinds of Mac.
    parts = []
    for arch in ('arm64', 'x86_64'):
        wheel = fetch('--python-version', '312', '--platform', f'macosx_13_0_{arch}')
        name = next(n for n in wheel.namelist() if '/capi/libonnxruntime.' in n and n.endswith('.dylib'))
        parts.append(out / f'{arch}.dylib')
        parts[-1].write_bytes(wheel.read(name))
    subprocess.run(['lipo', '-create', *parts, '-output', out / 'libonnxruntime.dylib'], check=True)
    for p in parts:
        p.unlink()
else:
    wheel = fetch()
    wanted = ('capi/onnxruntime.dll', 'capi/onnxruntime_providers_shared.dll', 'capi/DirectML.dll') if system == 'Windows' else ('/capi/libonnxruntime.so',)
    found = [n for n in wheel.namelist() if n.endswith(wanted) or (system == 'Linux' and wanted[0] in n)]
    assert found, 'no library in ' + ', '.join(n for n in wheel.namelist() if 'capi/' in n)
    for n in found:
        name = 'libonnxruntime.so' if system == 'Linux' else n.rsplit('/', 1)[-1]
        (out / name).write_bytes(wheel.read(n))
        print(name, (out / name).stat().st_size)
notices = out / 'licenses'
notices.mkdir(exist_ok=True)
for n in wheel.namelist():
    if n.rsplit('/', 1)[-1] in ('LICENSE', 'ThirdPartyNotices.txt'):
        (notices / f"ONNX-Runtime-{n.rsplit('/', 1)[-1]}{'' if n.endswith('.txt') else '.txt'}").write_bytes(wheel.read(n))
models = out / 'models'
models.mkdir(exist_ok=True)
for f in ('sam2.1-tiny-image.onnx', 'sam2.1-tiny-mask.onnx'):
    shutil.copy(root / 'public' / 'models' / f, models / f)
for f, to in ((root / 'LICENSE', 'Roundabout-LICENSE.txt'), (here.parent / 'NOTICE.md', 'NOTICE.md')):
    shutil.copy(f, notices / to)
