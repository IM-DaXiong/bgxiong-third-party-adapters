# ACE-Step music adapter

The V2 guest translates declared music operations to the pinned ACE-Step API. Nine diffusion checkpoints declare generation, cover, and repaint. Base and XL Base additionally declare extract, lego, and complete. Reference audio is passed through scoped SDK media leases. Query reads the accepted task from its original runtime instance.

The input declaration uses the selected checkpoint's sampling and shift capabilities. The original and XL Turbo infer eight steps with the built-in schedule. Shift3 uses its fixed shift, and Continuous accepts a shift between one and five. Cover adds source retention and noise blending. XL SFT cover defaults to 0.55 source-latent blending.

The companion runs on a host-assigned loopback port. It expects a package-owned Python environment under `venv/` and verified checkpoints under `resources/checkpoints/`. The resource declaration identifies the existing signed-distribution archives and the pinned upstream Base and XL SFT checkpoints. Install the weights and dependencies in the new managed runtime root before launch.

Source validation and WebAssembly build use the sibling SDK checkout.

```powershell
cargo build --locked --offline --release --target wasm32-wasip2 --manifest-path adapter/Cargo.toml
```

Upstream documentation and model artifacts are published by ACE-Step. [API documentation](https://github.com/ACE-Step/ACE-Step-1.5/blob/v0.1.8/docs/en/API.md) · [Base checkpoint](https://huggingface.co/ACE-Step/acestep-v15-base)

Build the engine wheel from the pinned source in `resources.json` using `uv build --wheel`. The candidate checks both the wheel and source archive. Run `python build_candidate.py --sdk-build <SDK receipt directory> --engine-wheel <wheel> --engine-source <source ZIP> --output <new proof directory>`. The SDK checks the compiled guest before writing the candidate receipt.

Prepare an isolated runtime with `python prepare_runtime.py --python <Python 3.12> --archives <verified wheelhouse ZIP directory> --engine-wheel <wheel> --engine-source <source ZIP> --model-library <prepared model directory> --all --output <new runtime directory>`. Replace `--all` with repeated `--model` arguments to select optional checkpoints. Run `tests/live_matrix.py` with that runtime, the SDK receipt directory, the candidate, and a WAV fixture to exercise the six standard operations. Use `--compare-planners` to run the same synthetic song and seed with 1.7B, 4B, and planning off. Use `--analysis-check` to exercise audio analysis, reuse of semantic codes, text formatting and a random example.

Text-to-music supports the three 5 Hz planners and an explicit disabled state. Audio-conditioned operations use the supplied audio directly. For a cover, supply the original song with its melody as the source. To accompany a dry vocal, use Complete or Lego with Base or XL Base.

The per-operation controls in companion/quality-fields.json drive the input schema, numeric presets and engine bindings. The pinned HTTP facade omits several parameters exposed by the inference library. The managed companion binds these values to each individual request, including sampler, wavelet and output settings. The planner uses the Windows PyTorch backend. Selecting another packaged planner loads it between queued jobs.

## Model library development checks

`resources.json` records the official repository, revision, relative paths, sizes and SHA-256 digests for nine diffusion checkpoints, three planners, and two shared components. `tests/upstream-coverage.json` records the fixed upstream source and the previous wheel comparison.

Run `python prepare_models.py --library <model-directory> --all --plan` to check planned bytes and available space on the selected volume. Omit `--plan` to prepare the snapshots. Use one or more `--model` arguments to select a subset. Run with the managed Python environment or a Python environment that provides `requests` and `filelock`. The model library uses same-volume hard links to share verified content between revision directories. Use an NTFS volume on Windows.

The preparation command verifies the locked files and shard indices before registering the new runtime. Microsoft Windows application setup and reference-host validation have separate acceptance records.

## Dataset and adaptation development checks

Prepare a labeled dataset with `companion/dataset.py` in the managed Python environment. `companion/training.py` preprocesses the verified dataset, runs the selected trainer (`lora` or `lokr`), and records the trained files and exact base revision. Give each training run a new output directory.

To stop an active training run, create an empty `stop` file in the run's output directory. The trainer observes the request between steps, leaves its existing checkpoints in place, and reports `cancelled.json`. Only completed runs write the registration receipt.

Run `venv/Scripts/python.exe companion/adaptations.py --runtime <runtime root> --training <training output directory>` to register the final weights. The command verifies the export and prints the content ID for the workbench's adaptation field. The selected weight is applied and released within the queued job. An explicit weight of zero leaves the registered adapter inactive during inference. `tests/live_matrix.py --adaptation-check <LoRA ID> <LoKr ID>` exercises both registrations and subsequent unadapted jobs through the SDK.

Advanced generation, cover, and repaint can request timed lyrics and alignment scores for each candidate. The result uses the fixed engine's cross-attention alignment. Advanced generation with a planner can also score the resulting audio with the engine's PMI and metadata scoring. The standard SDK operations retain their original audio result schema.
