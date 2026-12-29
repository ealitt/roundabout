#!/usr/bin/env python3
"""Fetches SAM 2.1 (tiny) and halves its size: the weights are stored in 16 bits and turned
back into 32 when the model opens, so it runs wherever ONNX runs. Needs: pip install onnx

The two files go to public/models/. They are not kept in git; the Pages workflow makes them.
SAM 2.1 is by Meta, Apache License 2.0. The ONNX export is Kentaro Wada's (osam, MIT).
"""
import hashlib, pathlib, sys, urllib.request
import numpy as np, onnx
from onnx import helper, numpy_helper, TensorProto

FROM = 'https://github.com/wkentaro/osam/releases/download/sam2.1/'
FILES = [
    ('sam2.1_tiny_preprocess.onnx', 'sam2.1-tiny-image.onnx', '5557482c56565f6a6c8206874b1a11c392cef8a1766477bf035b919092f2b619'),
    ('sam2.1_tiny.onnx', 'sam2.1-tiny-mask.onnx', '11a2c86fabbea9d0268213a9205c99a7f7e379caa0493bd13f5cca8ffaae6777'),
]
out = pathlib.Path(__file__).resolve().parent.parent / 'public' / 'models'


def halve(data):
    model = onnx.load_from_string(data)
    graph = model.graph
    casts = []
    for t in graph.initializer:
        if t.data_type != TensorProto.FLOAT or np.prod(t.dims) < 1024:
            continue
        a = numpy_helper.to_array(t)
        small = a.astype(np.float16)
        if not np.isfinite(small).all():
            continue
        name = t.name
        t.CopyFrom(numpy_helper.from_array(small, name + '_16'))
        casts.append(helper.make_node('Cast', [name + '_16'], [name], to=TensorProto.FLOAT))
    nodes = casts + list(graph.node)
    del graph.node[:]
    graph.node.extend(nodes)
    del graph.value_info[:]
    return model.SerializeToString()


out.mkdir(parents=True, exist_ok=True)
for source, name, sha in FILES:
    if (out / name).exists():
        continue
    local = pathlib.Path(sys.argv[1]) / source if len(sys.argv) > 1 else None
    data = local.read_bytes() if local else urllib.request.urlopen(FROM + source).read()
    if hashlib.sha256(data).hexdigest() != sha:
        sys.exit(f'{source} is not the file this was written for')
    small = halve(data)
    (out / name).write_bytes(small)
    print(name, len(data) // 10**6, 'MB to', len(small) // 10**6, 'MB')
