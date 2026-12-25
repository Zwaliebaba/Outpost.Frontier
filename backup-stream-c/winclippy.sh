# Clippy for the cfg(windows) code: run in a worktree with CARGO_TARGET_DIR set.
export CC_x86_64_pc_windows_msvc=/tmp/claude-0/-home-user-Outpost-Frontier/78d65fa5-a158-5dd5-9bbc-cc3c0c0685fe/scratchpad/winstub/clang-cl AR_x86_64_pc_windows_msvc=/tmp/claude-0/-home-user-Outpost-Frontier/78d65fa5-a158-5dd5-9bbc-cc3c0c0685fe/scratchpad/winstub/lib.exe
cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
