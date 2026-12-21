# superduper-dsp-sdk-macros

[![crates.io](https://img.shields.io/crates/v/superduper-dsp-sdk-macros.svg)](https://crates.io/crates/superduper-dsp-sdk-macros) [![docs.rs](https://img.shields.io/docsrs/superduper-dsp-sdk-macros)](https://docs.rs/superduper-dsp-sdk-macros)

Procedural macros for [superduper-dsp-sdk](https://crates.io/crates/superduper-dsp-sdk): `params!` turns a short list of `NAME = param(min, max).default(x).unit("dB")` lines into index constants and the parameter metadata table. You normally use it through the SDK, not directly.

Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp). MIT.
