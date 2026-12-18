# CodeMemoryPrime — Open-Core (BSL-1.1) Upgrade Ledger

> Sovereign local-first memory, AST indexing, and MCP acceleration roadmap.

---

## Nov 21, 2026 Upgrade Ledger

- [x] **Home Repo Cross-Repo Instruction Loading Audit (`DTBeauP-hso`)**: Added read-only `cmp home-audit [--json]` verifying `AGENTS.md`, child repo instruction files, `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1`, and Codex workspace config under the target workspace root.
- [x] **Hybrid Pyramid Search Upgrade (`sTQV3yDfdpQ`)**: Upgraded `path_hierarchical_query` from single-branch greedy lexical commit to Top-3 beam + character-trigram semantic similarity plus `bottom_up_pyramid_context`.
- [x] **Optional `--code-mode` 2-Tool MCP Gateway (`hLmYtFZOGKc` / Cloudflare Code Mode Pattern)**: Added `cmp --code-mode` exposing `cmp_discover` + `cmp_batch` with mutating-tool approval gate to cut upfront MCP schema tokens and round-trips.
- [x] **Minimalism & Anti-Bloat Guardrail (`OT0P3EbxtM8` / Jonathan Blow Insight)**: Kept new AST, storage, and retrieval upgrades lean, zero-dependency, and composable.
- [x] **Sovereign Runtime Interop**: Added `cmp runtime [--json]` supporting detached pure-Rust `herdr` agent session/socket detection (`Apache-2.0`) and isolated `chrome-devtools-mcp` Chromium verification (`Apache-2.0`).

---

## Dec 18, 2026 — Batch 23 Fail-Closed Memory Integrity & File Sealing (`FuYD_V2g3_4`)

> Source Synthesis: Batch 23 Research Synthesis | ADR: ADR-016 (Memory Seal, Reflector Guards & Fail-Closed Integrity)

- [x] **[P0] Fail-Closed `NULL` Hash Rejections, Stealth Tag Coverage, Markdown File Manifest & Monotonic Checkpoint Check (`FuYD_V2g3_4`, [memory_integrity.rs](src/memory_integrity.rs))**: Extracted `audit_all_memory_at(db_path, project)` failing closed on missing/`NULL` `integrity_hash`, expanded `detect_prompt_injection` to full `is_stealth_unicode_char` coverage (`U+E0001..E007F`, isolates, Variation Selectors), and added `compute_file_hmac_manifest`, `diff_memory_file_manifest`, and `audit_memory_checkpoint_monotonicity` (`6/6` `memory_integrity::tests` pass).
