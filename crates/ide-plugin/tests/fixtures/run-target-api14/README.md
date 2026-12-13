# Frozen API 1.4 run-target guest

`dist/plugin.wasm` is the execution fixture shipped in Osiris v0.1.40,
from commit `37c2a6048eea89d4f6db645622612358b643862b`, built against API 1.4.
The manifest exposes its `target` command under a separate plugin id.
When the plugin interfaces were renamed to `osiris:`, the binary was rebuilt
once from that commit's source and SDK, with only the names changed.
Keep this binary frozen: rebuilding it with the current SDK would stop testing
released guests. Its source is `crates/ide-plugin/tests/fixtures/execution/src/lib.rs`
at that commit. It registers a Composer override inheriting the shared cwd arguments.
