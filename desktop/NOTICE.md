# Notices for the desktop app

Roundabout for the desktop is Copyright (c) 2026 Eammon Littler, under the MIT license.

**In the app itself**

- Finding details, comparing pictures and the refinement of camera positions build on parts of
  [WebSfM](https://github.com/felixdahle/websfm), Copyright (c) 2026 Felix Dahle, MIT (`crates/solvers/LICENSE`).
- The marching cubes tables come from the `poisson_reconstruction` crate, MIT or Apache 2.0 (`crates/solvers/cubes`).
- Placing all photos at once is a port of [FlashSfM](https://github.com/harryzhangzhx/FlashSfM), Copyright 2026
  Hao Xuan Zhang and Zhengbo Zou, Apache License 2.0 (`crates/engine/src/flash/LICENSE-APACHE`). It was rewritten in
  Rust and changed so that it runs without an NVIDIA card; `crates/engine/src/flash/mod.rs` lists the changes. That
  folder and its shaders, `near.wgsl`, `pairs.wgsl` and `fit.wgsl`, stay under the Apache License 2.0. InstantGS, which comes with FlashSfM, is not part of this.
- Making a model lighter uses [meshoptimizer](https://github.com/zeux/meshoptimizer) by Arseny Kapoulkine, MIT, through the `meshopt` crate.
- Even squares come from [quadrs](https://github.com/vidstige/quadrs), MIT, which follows
  [Instant Meshes](https://github.com/wjakob/instant-meshes) by Wenzel Jakob and others, BSD 3-Clause.
- Reading files of Gaussian splats follows [splat-transform](https://github.com/playcanvas/splat-transform), Copyright (c)
  2011-2026 PlayCanvas Ltd., and [spz](https://github.com/nianticlabs/spz), Copyright (c) 2024 Niantic Labs, both MIT. Packed
  SPZ files are opened with `ruzstd`, MIT. Spreading points over splats by their area follows the idea of
  [3DGS-to-PC](https://github.com/Lewis-Stuart-11/3DGS-to-PC) by Lewis Stuart and others; none of its code is in here.
- Bridging gaps between depths uses `delaunator`, ISC, by Mapbox and others.
- Other Rust packages are listed in `Cargo.lock`, each under its own license. Their notices are in `licenses/Rust-packages.txt`.

The order of work and some ideas follow the published documentation of Spirula Studio and
LichtFeld Studio, which are under the GPL. The code is this project's own; none of theirs is in here.

The second look at each picture's depth, where the others confirm it, follows two papers by Qingshan Xu
and Wenbing Tao: *Multi-Scale Geometric Consistency Guided Multi-View Stereo* (2019) and *Planar Prior
Assisted PatchMatch Multi-View Stereo* (2020). Evening out noise follows *Bilateral Normal Filtering for
Mesh Denoising* by Youyi Zheng and others (2011).

**Next to the app, as files of their own**

- **SAM 2.1 (tiny)** by Meta, Apache License 2.0, in the ONNX files of the osam project (MIT).
  Its numbers are stored as 16 bit; nothing else is changed.
- **ONNX Runtime** by Microsoft, MIT. Its library is unchanged.
- **DirectX Shader Compiler** (Windows only) by Microsoft, University of Illinois/NCSA license.
- **FFmpeg**, LGPL 2.1 or later (LGPL 3 in the Windows and Linux builds, by BtbN). It is an unchanged program of its
  own, which you can replace. Its source is at ffmpeg.org; the version is in `licenses`.

**Only if you ask for it**

- **SAM 3** by Meta is not part of the app or its download. It is under Meta's
  [SAM License](assets/SAM_LICENSE.txt), which is not an open source license and restricts some
  uses. The app shows the license first, and downloads the model from Hugging Face
  (`danilobukvic/sam3-text-onnx`) only after you accept it. Meta does not endorse Roundabout.
