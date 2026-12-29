What this app loads for cutting out the object, and under which license:

models/sam2.1-tiny-image.onnx, models/sam2.1-tiny-mask.onnx
  SAM 2.1 (tiny), Copyright Meta Platforms, Inc. and affiliates. Apache License 2.0, see apache-2.0.txt.
  https://github.com/facebookresearch/sam2
  ONNX files from https://github.com/wkentaro/osam (MIT, Copyright (c) Kentaro Wada).
  Changed: the weights are stored as 16 bit numbers.

ort/
  ONNX Runtime Web, Copyright (c) Microsoft Corporation. MIT License.
  https://github.com/microsoft/onnxruntime

Loaded from huggingface.co only when an object is named by a word:
  Grounding DINO (tiny), IDEA Research. Apache License 2.0, see apache-2.0.txt.
  https://github.com/IDEA-Research/GroundingDINO
