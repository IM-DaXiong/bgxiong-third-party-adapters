# ACE-Step music adapter

The V2 guest translates declared music operations to the pinned ACE-Step 1.5.0 API. Turbo provides generation, cover, and repaint. Base additionally provides extract, lego, and complete. Reference audio is passed through scoped SDK media leases. Query reads the accepted task from its original runtime instance and returns all successful audio outputs.

The input declaration exposes sampling steps, sampling method, and an optional seed for both models. Base defaults to 48 steps and also exposes guidance and timestep shift. Turbo defaults to 8 steps. Cover adds source retention and noise blending. Each editable value is sent to ACE-Step; omitted values use the defaults declared by the adapter.

The companion runs on a host-assigned loopback port. It expects a package-owned Python environment under `venv/` and verified checkpoints under `resources/checkpoints/`. The resource declaration identifies the existing signed-distribution archives and the upstream Base checkpoint. Install the weights and dependencies in the new managed runtime root before launch.

Source validation and WebAssembly build use the sibling SDK checkout.

```powershell
cargo build --locked --offline --release --target wasm32-wasip2 --manifest-path adapter/Cargo.toml
```

Upstream documentation and model artifacts are published by ACE-Step. [API documentation](https://github.com/ACE-Step/ACE-Step-1.5/blob/v0.1.8/docs/en/API.md) · [Base checkpoint](https://huggingface.co/ACE-Step/acestep-v15-base)

For a frozen SDK build, run `python build_candidate.py --sdk-build <SDK receipt directory> --output <new proof directory>`. The SDK checks the compiled guest before writing the candidate receipt. The resulting folder contains the V2 adapter and the hashed companion declaration for host integration testing.

Prepare an isolated Windows CUDA runtime with `python prepare_runtime.py --python <Python 3.12> --archives <verified offline ZIP directory> --base <Base checkpoint directory> --output <new runtime directory>`. The Base directory supplies all checkpoint files described in `resources.json`. Run `tests/live_matrix.py` with that runtime, the SDK receipt directory, the candidate, and a WAV fixture to exercise all six operations through the reference host.
