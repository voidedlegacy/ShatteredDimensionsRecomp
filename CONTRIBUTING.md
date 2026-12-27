# Contributing to ShatteredDimensionsRecomp

## Report a bug

Search existing issues first. If yours is new, choose **Bug report** and include the shortest steps that reproduce it.

- For gameplay issues, name the level and checkpoint. Mention whether a restart changes the result.
- For graphics or speed issues, include the frame cap, resolution, window size and any settings you changed mid-level.
- For build failures, include the first error, the SDK version and the command with personal paths replaced by placeholders.

Use only the relevant lines from `~/Library/Logs/Shattered Dimensions.log`. Remove usernames, local paths and device identifiers before posting. Never upload game files, saves, keys, disassembly, generated sources, builds or memory dumps.

## Test a change

Run the same Rust checks as [CI](.github/workflows/ci.yml) from the repository root. These checks work without game files. Tests that require the recompiled game are skipped when it is unavailable.

```sh
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

For changes to the Mac app, follow the [build guide](README.md#build-and-play) and describe what you verified. For performance changes, compare the same checkpoint, camera, frame cap and resolution. Separate loading and first-run shader compilation from steady gameplay.

## Open a pull request

1. Keep each change focused. Add a regression test when practical.
2. Review `git status --short` and `git diff --cached` before committing. The ignore file uses an allowlist. Add only the exact new source paths you need.
3. Explain what changed, which checks passed and what you could not test. Include attribution for third-party contributions.

Submit only material you have permission to share under the [project license](LICENSE). Keep original third-party notices intact.
