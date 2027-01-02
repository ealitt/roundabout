#!/usr/bin/env python3
"""Gathers what a release needs besides our own programs: ONNX Runtime from PyPI, SAM 2.1 from
public/models and the example scans from public/examples. FFmpeg is put in place by the
workflow. Usage: collect.py OUT_DIR"""
import io, pathlib, platform, shutil, subprocess, sys, tempfile, zipfile

here = pathlib.Path(__file__).resolve().parent
root = here.parent.parent
out = pathlib.Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
system = platform.system()
# The last version whose wheels still cover Intel Macs. On Windows this one runs SAM on the
# processor. DirectML would use the graphics card, but passing DirectML.dll on means accepting
# Microsoft's terms for it, so that is left to whoever builds the app.
package, version = 'onnxruntime', '1.23.2'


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
    wanted = ('capi/onnxruntime.dll', 'capi/onnxruntime_providers_shared.dll') if system == 'Windows' else ('/capi/libonnxruntime.so',)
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
desktop = here.parent
for f, to in (
    (root / 'LICENSE', 'Roundabout-LICENSE.txt'),
    (desktop / 'NOTICE.md', 'NOTICE.md'),
    (desktop / 'crates/engine/src/flash/LICENSE-APACHE', 'FlashSfM-LICENSE.txt'),
    (desktop / 'crates/engine/src/flash/NOTICE', 'FlashSfM-NOTICE.txt'),
    (desktop / 'crates/solvers/LICENSE', 'WebSfM-LICENSE.txt'),
    (desktop / 'crates/solvers/cubes/LICENSE', 'poisson_reconstruction-LICENSE.txt'),
    (desktop / 'assets/APACHE-2.0.txt', 'SAM-2-Apache-2.0.txt'),
    (desktop / 'AGENTS.md', '../AGENTS.md'),
):
    shutil.copy(f, notices / to)
# The examples with their credits. A phone scan gives only its photos, since depth isn't read here.
examples = root / 'public' / 'examples'
shutil.copytree(examples, out / 'examples', ignore=shutil.ignore_patterns('*.zip'), dirs_exist_ok=True)
for z in examples.glob('*/*.zip'):
    with zipfile.ZipFile(z) as f:
        for n in f.namelist():
            if n.endswith('.jpg'):
                (out / 'examples' / z.parent.name / n.rsplit('/', 1)[-1]).write_bytes(f.read(n))
