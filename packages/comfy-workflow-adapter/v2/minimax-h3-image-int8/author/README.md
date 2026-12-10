# MiniMax H3-Image ComfyUI candidate

Version `1.0.1`, plugin `local.bgx.minimax-h3-image-comfy-int8`. Two image.generate contracts expose separate text-to-image and reference-edit models. Editing accepts one to sixteen ordered image leases. The workbench exposes ten aspect ratios and 2K/4K resolution dropdowns. Explicit package-owned size presets replace width/height entry. Prompt and seed pass through unchanged. Sampling uses six steps and CFG 1.

## Build and verify

Run `cargo test --locked` from this directory. Set SDK_ROOT to the sibling bgxiong-adapter-sdk checkout. Its target/debug/bgx-adapter-v2.exe supports these commands (replace placeholders with absolute paths).

```
bgx-adapter-v2 build --sdk SDK_ROOT --project AUTHOR_ROOT
bgx-adapter-v2 check --sdk SDK_ROOT --worker WORKER_EXE --project AUTHOR_ROOT
bgx-adapter-v2 pack --sdk SDK_ROOT --project AUTHOR_ROOT --out NEW_CANDIDATE_DIRECTORY
```

The SDK-generated author kit is pinned in template-lock.json. Ordered uploads, checkpoints, query and download reuse the existing independent FLUX.2 adapter implementation. No SDK or application source changes are required for this stage.

Nine native behavior tests invoke the real Adapter entry point through recorded Host ports using the same frozen native workflows as WASM. They cover LF-stable schema digests, capabilities, 0/1/2/4/16 references and shrinking reference lists, order, missing leases/files, invalid inputs, service/node/model preflight, one submission, uncertain acceptance, checkpoint failures, fresh-host recovery, queue states, output nodes and PNG dimensions. These tests simulate HTTP and storage. Live acceptance is recorded separately in the main repository H3-Image handoff plan.

## Frozen resource handoff

SOURCE.json records the source commit and exact workflow/model digests. Both workflows under workflows/ came from the resource host running ComfyUI 0.45.0 (989d93d0). Node 4 owns prompt, dimensions and ordered image conditioning. Node 6 owns seed, node 8 saves the output, nodes starting at 9 are created dynamically for ordered references. All example image links are replaced by exactly the current images.image_N list. Each node definition is checked separately to stay within the SDK buffered-response budget.

The resource host verified 2K/4K text generation and 2K single/two-reference editing directly. Both operations expose 2K (about 4 MP) and 4K (about 16 MP). The 4K dimensions follow the upstream README size table; 2K halves each dimension and rounds to the 32px node grid. Ratios: 1:1, 4:3, 3:4, 3:2, 2:3, 16:9, 9:16, 21:9, 2.35:1, 2.39:1. Cinema sizes use the same approximately 16 MP area with 32px alignment. All workflow JSON files are pinned byte-for-byte with -text attributes. The prior synthetic workflows and their pending-workflow rejection test were retired when these real graphs became available. Current lifecycle tests exercise these graphs.

Application installation, UI, Creator/MCP and public release acceptance remain separate from SDK live integration. Release installation and download evidence is recorded separately. PNG checking inside the adapter inspects the signature and IHDR dimensions. Live verification must also fully decode downloaded output.

Reference limit: the MiniMax official README supports up to 16 images. ComfyUI Autogrow permits 100 node inputs; that node capacity is not the model support limit. https://github.com/MiniMax-AI/MiniMax-H3-Image#introduction
