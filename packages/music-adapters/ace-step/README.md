# ACE-Step music adapter

The V2 guest translates declared music operations to the pinned ACE-Step 1.5.0 API. Turbo and the official XL SFT checkpoint provide generation, cover, and repaint. Base additionally provides extract, lego, and complete. Reference audio is passed through scoped SDK media leases. Query reads the accepted task from its original runtime instance and returns all successful audio outputs.

The input declaration exposes sampling steps, sampling method, and an optional seed for all three models. Base defaults to 48 steps and XL SFT to 50. Both expose guidance and timestep shift. Turbo defaults to 8 steps. Cover adds source retention and noise blending. XL SFT cover defaults to 0.55 source-latent blending to preserve articulation when the original contains the requested lyrics. Set this to zero for a freer reinterpretation. Each editable value is sent to ACE-Step; omitted values use the defaults declared by the adapter.

The companion runs on a host-assigned loopback port. It expects a package-owned Python environment under `venv/` and verified checkpoints under `resources/checkpoints/`. The resource declaration identifies the existing signed-distribution archives and the pinned upstream Base and XL SFT checkpoints. Install the weights and dependencies in the new managed runtime root before launch.

Source validation and WebAssembly build use the sibling SDK checkout.

```powershell
cargo build --locked --offline --release --target wasm32-wasip2 --manifest-path adapter/Cargo.toml
```

Upstream documentation and model artifacts are published by ACE-Step. [API documentation](https://github.com/ACE-Step/ACE-Step-1.5/blob/v0.1.8/docs/en/API.md) · [Base checkpoint](https://huggingface.co/ACE-Step/acestep-v15-base)

For a frozen SDK build, run `python build_candidate.py --sdk-build <SDK receipt directory> --output <new proof directory>`. The SDK checks the compiled guest before writing the candidate receipt. The resulting folder contains the V2 adapter and the hashed companion declaration for host integration testing.

Prepare an isolated Windows CUDA runtime with `python prepare_runtime.py --python <Python 3.12> --archives <verified offline ZIP directory> --base <Base checkpoint directory> --output <new runtime directory>`. Pass --xl-sft with the pinned ACE-Music/acestep-v15-xl-sft snapshot to enable the XL model. The Base directory supplies all checkpoint files described in `resources.json`. Run `tests/live_matrix.py` with that runtime, the SDK receipt directory, the candidate, and a WAV fixture to exercise all six operations through the reference host.

Version 1.0.6 enables the locally installed 5 Hz composition planner for text-to-music. Select Turbo with the 1.7B planner to start from a caption and lyrics. Separate musical structure tags and singable lines in the lyrics. For a cover, supply the original song with its melody as the source. A style reference is optional. To accompany a dry vocal, use Base Complete or Lego with the desired tracks.

The per-operation controls in companion/quality-fields.json drive the input schema, numeric presets and engine bindings. The pinned HTTP facade omits several parameters exposed by the inference library. The managed companion binds these values to each individual request, including sampler, wavelet and output settings. The planner uses the Windows PyTorch backend. Selecting another packaged planner loads it between queued jobs.

## Model library development checks

`resources.json` records the official repository, revision, relative paths, sizes and SHA-256 digests for nine diffusion checkpoints, three planners, and two shared components. `tests/upstream-coverage.json` records the fixed upstream source and the installed wheel comparison. The 1.0.7 candidate still declares Turbo, Base and XL SFT for generation.

Run `python prepare_models.py --library <model-directory> --all --plan` to check planned bytes and available space on the selected volume. Omit `--plan` to prepare the snapshots. Use one or more `--model` arguments to select a subset. Run with the managed Python environment or a Python environment that provides `requests` and `filelock`. The model library uses same-volume hard links to share verified content between revision directories. Use an NTFS volume on Windows.

To prepare an isolated 1.0.7 runtime with the 4B planner, add `--model-library <model-directory> --model acestep-5Hz-lm-4B` to the existing `prepare_runtime.py` command. The installer verifies all locked files and the shard index before registering the new runtime. The application model library picker and the complete generation matrix are separate integration work.
