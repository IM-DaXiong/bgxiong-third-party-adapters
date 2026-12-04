# Text tool support

The SDK source in text_tools.rs and the agent-turn.schema.json contract come from bgxiong-adapter-sdk commit `1f975e76a5c6787d22d4291e0d3a0fa07a09b234`. Preserve LICENSE-SDK with the vendored module. The adapter wrapper extends ordinary chat schemas and implements host response envelopes, measurements and model limits. Each package owns model identity, credential selection, the upstream endpoint, media handling and error reporting.
