
## Operation preflight source implementation (unreleased)

The isolated video-speech work adds a metadata-only `probe` kind, `operation_preflight`. Require `operation-preflight-v1` and, for driving-audio video, `video-speech-v1`. Select a discovered operation using the same model/operation/schema identity as submit, provide its schema-valid input and frozen configuration, and provide media summaries only. The runtime permits diagnostic logging only; unknown service/model readiness must be blocked. No uploads, generation or checkpoint writes are authorized. See [video-speech profile](profiles/video-speech-v1/README.en.md). This source increment is uncompiled and untested; generated types and public SDK release are pending.

## Dynamic model catalog (dynamic-model-catalog-v1)

Authors declare `modelSource.kind=adapterProbe` instead of baking `modelIds` into capabilities.

1. Require host feature `dynamic-model-catalog-v1`.
2. Implement `probe(kind=model_catalog)` over `host-http` against your own catalog (example: `GET /engines`) and return `{kind:"model_catalog",sourceRevision,sourceExpiresAt,models[]}`.
3. The host caches/publishes that snapshot; `submit` must use the frozen public `modelId` and must not refresh the catalog again.
4. See `examples/dynamic-text-catalog/` and `tests/mock_service.py`.
5. Pack with the public SDK authoring tools; after install, refresh the source in the desktop picker—no main-repo PR.

Run the isolated tutorial from contract/v2 after generating the example Cargo lockfile and using SDK build and check. Pass the SDK artifact directory containing runtime/ as the first argument. The test starts its own loopback service on a random port and uses no credential.

    python tests/test_dynamic_catalog.py <SDK_RELEASE> examples/dynamic-text-catalog
