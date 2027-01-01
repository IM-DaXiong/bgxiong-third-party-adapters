# MOSS-TTS

This package contains an independent WebAssembly adapter and a local session manager.
The CPU build uses the [audio.cpp 0.9.9 Windows x64 portable distribution](https://github.com/0xShug0/audio.cpp/releases/tag/v0.9.9).
Retain its original LICENSE with its server and runtime libraries. Review redistribution rights for the runtime and bundled third-party DLLs before publication.

Model files are excluded. The user chooses one of [v1.5](https://huggingface.co/christopherthompson81/MOSS-TTS-v1.5-GGUF) and [Local v1.5](https://huggingface.co/audio-cpp/audio.cpp-gguf). Refer to the upstream model cards for their terms. URLs, revisions, sizes and LFS identities are locked in plugin.json. The builder does not fetch model files.
