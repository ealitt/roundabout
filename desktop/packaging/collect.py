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
with tempfile.TemporaryDirectory() as t:
    subprocess.run([sys.executable, '-m', 'pip', 'download', '--no-deps', '--only-binary=:all:', '-d', t, f'{package}=={version}'], check=True)
    file = next(pathlib.Path(t).glob('*.whl'))
    wheel = zipfile.ZipFile(io.BytesIO(file.read_bytes()))  # not kept open, or Windows can't delete it
    names = wheel.namelist()
    wanted = {
        'Windows': lambda n: n.endswith(('capi/onnxruntime.dll', 'capi/onnxruntime_providers_shared.dll', 'capi/DirectML.dll')),
        'Darwin': lambda n: '/capi/libonnxruntime.' in n and n.endswith('.dylib'),
        'Linux': lambda n: '/capi/libonnxruntime.so' in n,
    }[system]
    found = [n for n in names if wanted(n)]
    assert found, f'no library in {file.name}: ' + ', '.join(n for n in names if 'capi/' in n)
    for n in found:
        name = pathlib.PurePosixPath(n).name
        if system == 'Darwin':
            name = 'libonnxruntime.dylib'
        if system == 'Linux':
            name = 'libonnxruntime.so'
        (out / name).write_bytes(wheel.read(n))
        print(name, (out / name).stat().st_size)
    notices = out / 'licenses'
    notices.mkdir(exist_ok=True)
    for n in names:
        if n.rsplit('/', 1)[-1] in ('LICENSE', 'ThirdPartyNotices.txt'):
            (notices / f"ONNX-Runtime-{n.rsplit('/', 1)[-1]}{'' if n.endswith('.txt') else '.txt'}").write_bytes(wheel.read(n))
models = out / 'models'
models.mkdir(exist_ok=True)
for f in ('sam2.1-tiny-image.onnx', 'sam2.1-tiny-mask.onnx'):
    shutil.copy(root / 'public' / 'models' / f, models / f)
for f, to in ((root / 'LICENSE', 'Roundabout-LICENSE.txt'), (here.parent / 'NOTICE.md', 'NOTICE.md')):
    shutil.copy(f, notices / to)
