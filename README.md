# CodeMemoryPrime (`cmp` / `cmp-pro`)

[![Language: Rust](https://img.shields.io/badge/Language-Rust-orange.svg)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![MCP: 2.0 Operator](https://img.shields.io/badge/MCP-2.0_Operator-blueviolet)](https://modelcontextprotocol.io/)
[![npm: codememory-prime](https://img.shields.io/badge/npm-codememory--prime%401.2.0-cb3837)](https://www.npmjs.com/package/codememory-prime)
[![Platforms: Linux | macOS | Windows](https://img.shields.io/badge/Platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%28Zero%20FUSE%29-success)](https://github.com/kichikubeihei/CodeMemoryPrime/releases/latest)
[![SQLite: Bundled FTS5 + AST](https://img.shields.io/badge/SQLite-Bundled_FTS5_%2B_AST-informational)](https://github.com/kichikubeihei/CodeMemoryPrime)

> **Cut MCP tool schema bloat by 96.57% (`~508`–`527` tokens idle across 39 cartridges / 111 tools) in pure Rust on Linux, macOS, and Windows — zero `/dev/fuse` required.**

Cross-platform `mcpfs` alternative & local SQLite AST symbol memory (`-97.27%` cloud file tokens, `0.02 ms` FTS5 recall, 1,020 offline Grimoire spells) for **Claude Code, Claude Desktop, Cursor, Windsurf, VS Code (Roo/Cline), and Antigravity**. Pre-installed **`core.onboarding`** lets your AI scan your machine and convert existing raw MCP servers into lazy-loaded cartridges dry-run-first.

🌐 **Website**: [codememoryprime.com](https://codememoryprime.com) | 📦 **Releases (v1.2.0)**: [GitHub Releases](https://github.com/kichikubeihei/CodeMemoryPrime/releases/latest) | 📚 **npm**: [`codememory-prime`](https://www.npmjs.com/package/codememory-prime) | 📖 **Beginner Guide**: [BEGINNER_SETUP_GUIDE.md](BEGINNER_SETUP_GUIDE.md)

---

## ⚡ Zero-Friction Install (Dry-Run First, 5 Platforms)

Prebuilt archives with unified `SHA256SUMS.txt` ship for **Linux (`x86_64`, `aarch64`)**, **macOS (`arm64`, `x86_64`)**, and **Windows (`x86_64`)**.

### Option 1: Universal Dry-Run Installer via `npx` (Recommended)

```bash
# 1. Inspect OS, binary URL, SHA-256 checksum & IDE configs without touching disk
npx codememory-prime --dry-run

# 2. Install SHA-256 verified binary + 39 cartridges (auto-mounts core.onboarding)
npx codememory-prime --apply

# 3. Verify health, cartridges, Grimoire ROM & offline license
cmp-pro doctor --json
```

### Option 2: Homebrew (macOS & Linux)

```bash
brew install --formula https://raw.githubusercontent.com/kichikubeihei/CodeMemoryPrime/main/Formula/cmp-pro.rb
```

### Option 3: Build Open-Source Core + `cmp --operator` (MIT) from Source

```bash
cargo install --git https://github.com/kichikubeihei/CodeMemoryPrime.git --bin cmp --force && cmp install --all
```

Run the open-source 6-tool zero-FUSE Matrix Operator directly from `cmp` too:
```bash
cmp --operator
```

### Built-In Zero-Friction Onboarding (`core.onboarding`)

On first boot in `--operator` mode, `cmp-pro` automatically mounts **`core.onboarding`** alongside `core` so your AI assistant can complete setup with minimal user effort:
* **Read-only machine & editor scan**: Detects OS, RAM/GPU, Ollama, Tailscale mesh nodes, and existing IDE MCP configs (collects env var *names* only — never reads or transmits secret values).
* **Dry-run MCP-to-Cartridge conversion**: Previews converting verbose raw MCP servers into lazy-mounted Matrix Operator cartridges (`dry-run` before `apply` or `apply-and-disable`).
* **Local offload tuning**: Recommends hardware-matched Ollama models or Tailscale GPU offload and marks onboarding complete in `~/.cmp/onboarding_complete.json`.

---

## ⚔️ Matrix Operator vs. `mcpfs` vs. Raw Multi-MCP

How does `cmp-operator` compare against loading raw MCP tool schemas every turn or mounting MCP servers via a FUSE bridge like `mcpfs`?

| Dimension | Raw Multi-MCP (5 servers) | VFS Bridges (e.g. `mcpfs`) | **CMP Matrix Operator (`cmp-operator`)** |
| :--- | :--- | :--- | :--- |
| **OS & Kernel Requirements** | Linux, macOS, Windows | Linux (requires FUSE / `/dev/fuse`) | **Linux, macOS, Windows — pure Rust, zero FUSE** |
| **Idle Schema Overhead** | ~14,800 tokens / turn (~80 tools) | Very low (shell + virtual file reads) | **~508–527 tokens / turn** (6 meta-tools across 39 cartridges / 111 tools) |
| **20-Turn Schema Tax (5 servers)** | 296,000 tokens | Low (pays file-read / bash turns) | **10,160 tokens (-96.57% measured)** |
| **Tool Discovery & Wire** | Dumps every full JSON schema every turn | Mounts MCP tools as files via FUSE | **Progressive disclosure (`op_find`, `op_loadout`, `op_doc`, `op_exec`) + `BNW1` wire** |
| **Migrating Existing MCPs** | Manual JSON edits per IDE | Manual bridge configuration | **Pre-installed `core.onboarding` scans IDEs & converts raw MCPs dry-run-first** |
| **Codebase AST & Memory** | Requires separate servers | Transport / mount layer only | **Built-in SQLite FTS5 + AST graph (-97.27% file tokens, `0.02 ms` recall, fail-closed HMAC)** |
| **Install & Verification** | Separate Node / Python / `uv` runtimes | FUSE kernel setup + mount bridge | **`npx codememory-prime --dry-run` -> `--apply` (SHA-256 verified single binary)** |

> **Note:** VFS bridges like `mcpfs` are a clean Linux-first approach for bash-driven agents. Matrix Operator solves the same context-bloat bottleneck natively on Linux, macOS, and Windows with zero `/dev/fuse` setup while bundling AST symbol search, offline Grimoire spells, fail-closed memory integrity, and automated raw-MCP migration.

---

## 📊 Measured Benchmarks (Dec 2026 — `scripts/run_release_benchmarks.py`)

Directly measured against the native Rust binary and public catalog (`v1.2.0` ships `39` signed public cartridges / `111` tools at `527` strict-lint `cl100k_base` idle tokens; the Dec 2026 44-pack benchmark suite measured `508` idle tokens):

| Benchmark Suite | Baseline / Comparison | CMP-Pro Measured Result | Key Reduction / Timing |
| :--- | :--- | :--- | :--- |
| **1. Cloud-Only Context Savings** | 106,204 raw file tokens (5 multi-file lookups) | 2,895 CMP AST tokens (`median 87.31 ms`) | **-97.27% cloud file tokens** (`49.4%` `CMP1` vs pretty JSON) |
| **2. Local Ollama Agentic Offload** | Cloud LLM tokens for 3 bulk review prompts | 7,328 tokens on `qwen2.5-coder:14b` (`76.59–79.98 tok/s`) | **100.0% cloud offloaded** (`$0.00` cloud API spend) |
| **3. Matrix Operator vs Multiple MCPs** | 20 turns x 5 raw MCP servers (296,000 tokens) | 10,160 tokens (`508` measured benchmark / `527` `v1.2.0` idle) | **-96.57% (20t)** / **-99.72% idle** (44-pack suite) |
| **4. Memory Recall & Dead-End Block** | 40 seeded failure/solution entries, 20 FTS5 queries | `p50 0.0197 ms` / `p95 0.0324 ms` | **100.0% top-1** / **100.0% top-3 precision** |
| **5. Grimoire Spell Lookup vs Scratch** | 33,515 modeled scratch+2 debug retries (6 spells) | 11,203 measured lookup tokens (`median 8.89 ms`) | **-66.57% tokens** (`1,020` offline spells) |
| **6. Bifrost Wire + DSL Shorthand** | Expanded Rust state-machine/WAL + verbose prompts | `51.38 us` / `23.27 us` transpile | **-78.59% DSL** / **-53.2% Wire compression** |

Run the live zero-dependency verification script yourself across Linux, macOS, or Windows (spawns `cmp-pro --operator` over isolated stdio JSON-RPC 2.0 when installed, or prints the verified baseline):

```bash
python3 scripts/benchmark_mcp_bloat.py
```

---

## 🥊 Competitive Analysis: CodeMemoryPrime vs. RepoMesh vs. Project Atlas vs. Seraph

How does CodeMemoryPrime compare to competing repository context tools and AI mesh architectures?

| Architectural Dimension | RepoMesh (`repomesh.app`) | Project Atlas (`ignitesolutions`) | Seraph Prime (ACOS) | **CodeMemoryPrime Core (`cmp`)** |
| :--- | :---: | :---: | :---: | :---: |
| **Primary Engine & Architecture** | Closed / Remote Service | Python CLI + Markdown Files | Bespoke In-House Node Setup | **Bare-Metal Rust + Bundled SQLite FTS5** |
| **Token Quota Reduction** | ~20% fewer tokens | N/A (Reads full markdown files) | High (Local inference offload) | **🔥 70% – 85% Net Savings (81.4% avg)** |
| **Codebase Navigation & Symbols** | Remote GitHub Indexing | File-diff lists in `project-atlas/`| Offline Docs / RAG files | **Sub-10ms Tree-sitter AST + Recursive CTEs** |
| **MCP Tool Schema Overhead** | Standard (10k–15k tokens/turn) | Skill-specific | Shell / script based | **4-Pillar Consolidation (~1,500 tokens/turn)** |
| **Proactive Bug & Dead-End Blocking**| ❌ None (Rediscovery only) | ❌ None | ⚠️ Manual markdown notes | **✅ Failure Vault (Blocks repeated regressions)** |
| **Algorithmic Knowledge Base** | ❌ None | ❌ None | ⚠️ General RAG | **✅ Grimoire Algorithmica (<2ms verified spells)**|
| **Task & Compiler Exit-Code Gates**| ❌ None | ⚠️ Markdown `evidence.md` | ✅ Verifiable Captures (7.8k) | **✅ HMAC-SHA256 Task Gates (`lock_task_gates`)** |
| **Cryptographic Memory Integrity** | ❌ None | ❌ None | ⚠️ Audit scripts | **✅ Merkle Tree Roots & HMAC Tamper Detection** |
| **100% Offline-First Sovereignty** | ❌ Cloud / Remote Dependent | ✅ Local Filesystem | ✅ Private Local Mesh | **✅ 100% Offline SQLite (Zero Cloud Deps)** |
| **1-Command Universal Installation**| Dedicated installer | Manual skill & python setup | Bespoke multi-machine | **`curl \| bash` & `cmp install --all`** |
| **Supported Assistants** | Cursor / Claude Code | Claude Code only | Custom environment | **Claude Desktop, Cursor, Windsurf, VS Code, Antigravity** |

---

## 🏛️ The 4 Consolidated Pillars & Capabilities

### 1. `cmp_search` — Codebase Navigation, Complexity Radar & Web Ingestion
* **Sub-10ms Hybrid RRF AST Search (`action="search"`, `action="find_by_file"`)**: Combines SQLite FTS5 multi-term tokenization, AST symbol extraction (Rust, TypeScript/JS, Python, Go, Svelte 5 SFCs), and vector similarity with automatic git-diff incremental re-indexing.
* **Proactive Dead-End Interception**: Automatically queries the Failure Vault during every code search and warns the agent if a matching approach previously caused crashes or regressions.
* **Architectural Complexity Radar (`action="complexity_radar"`, `action="file_metrics"`)**: Identifies high-urgency refactoring hotspots by tracking nesting depth, function count, afferent/efferent coupling, instability index, token cost, and code smells (e.g., `ASYNC_WATERFALL_IN_LOOP`).
* **Workspace Route Tracer (`action="trace_routes"`)**: Automatically maps HTTP/API endpoints and frontend routes across your repository.
* **1-Step Web & Documentation Ingestion (`url_to_ingest`)**: Fetches, cleans, and indexes external documentation URLs directly into local SQLite project memory.

### 2. `cmp_architect` — Solution Vault, Failure Vault, UI Studio & Safe Refactoring
* **Solution Vault (`vault_solution`, `query_solution_vault`)**: Stores verified algorithms and implementation patterns alongside compiler exit codes (`0`) and test pass rates, protected by **SHA-256 HMAC anti-tamper signatures** and 60-day staleness decay.
* **Failure Vault (`record_failure`, `query_dead_ends`)**: Records regression causes, stack traces, severity (`FATAL_CRASH`, `SECURITY_EXPLOIT`, `PARADIGM_LIMITATION`, `PERFORMANCE_WALL`), and suggested alternatives so agents never repeat dead-ends.
* **Open-Source Grimoire Algorithmica (`query_grimoire`, `get_grimoire_contract`)**: Instant semantic lookup into peer-reviewed, contract-verified algorithms across Python, TypeScript, Go, Dart, and Rust.
* **Anti-Monolith & Blast Radius Evaluator (`evaluate_refactor`)**: Scans workspaces for oversized monoliths and calculates failure-aware blast radius before refactoring.
* **Architectural Slop Interceptor (`intercept_architectural_slop`)**: Static gate that rejects swallowed exceptions (`catch {}`, `except: pass`, `if let Err(_) = ... {}`), leftover `todo!()` / `unimplemented!()` macros, unresolved Promise mocks, and tight-loop heap allocations (`.clone()` in loops).
* **UI Design Studio & A11y / Zero-CLS Auditor (`audit_ui_a11y`, `store_ui_component`, `query_ui_components`, `store_design_pattern`, `query_design_patterns`)**: Audits Svelte/React/HTML components for missing ARIA attributes and Cumulative Layout Shift (CLS) risks, and vaults reusable typed UI components.
* **AdaptivePaste Domain Projection (`adaptive_paste`)**: Automatically translates generic vaulted algorithms into your project's domain vocabulary.
* **Spec Alignment & SemVer Advisor (`align_spec`, `lock_decisions`, `semver_advice`, `apply_semver`)**: Locks Architectural Decision Records (ADRs) and computes automated Semantic Versioning bumps.

### 3. `cmp_audit` — DevSecOps, Cryptographic Integrity & Quality Contracts
* **Cryptographic Memory Integrity (`full_repo_audit`)**: Verifies HMAC-SHA256 signatures across stored memories and computes a **Merkle Tree branch root** to detect database tampering.
* **DevSecOps Secret & RCE Scanner (`security_check`, `audit_secrets`)**: Scans code for exposed API keys (Anthropic, OpenAI, Google/Gemini, AWS, GitHub PATs, private keys) and dangerous RCE patterns (`curl | bash`, `rm -rf /`, `eval()`, unsandboxed `exec()`).
* **Dynamic Task Ledger Gates (`lock_task_gates`, `verify_task_gate`, `get_task_ledger`)**: Locks objective compiler, linter, and test commands that must return exit code `0` before a task is marked complete.
* **Grimoire Gauntlet & Harvesting (`run_grimoire_gauntlet`, `harvest_winning_algorithm`)**: Runs candidate algorithms through property tests, 5 Anti-Cheat Sentinels, and multi-scale asymptotic benchmarks.
* **Adversarial Test Generation (`generate_adversarial_tests`)**: Generates boundary-condition test harnesses (empty states, max payloads, overflow, concurrency, null safety).
* **Proactive Repo Solution Miner (`mine_repo_solutions`)**: Scans passing repositories to extract verified functions into the Solution Vault.
* **Context Hygiene (`clean_stale_memory`, `prune_slop`)**: Purges orphaned AST chunks when files are deleted/renamed and strips conversational AI filler.

### 4. `cmp_system` — Cross-Session Intelligence, Research Vault & Model Routing
* **Turn-1 Session Handoffs (`save_handoff`, `load_handoff`)**: Persists structured cross-session handoffs with epistemic evidence tiers and `prohibited_repetition` lists.
* **Session Observations & Timeline (`record_observation`, `search_observations`, `get_session_timeline`)**: Granular chronological event ledger tracking tool executions and file modifications across sessions.
* **Cryptographic Research Vault (`record_research`, `query_research`)**: Indexes technical papers, YouTube architecture breakdowns, and actionable upgrade blueprints across all projects.
* **Quota-Aware Model Router (`recommend_model`)**: Recommends the optimal model tier ($0.00 local/Tailscale Ollama GPU vs. Cloud Flash/Sonnet/Pro) based on task type and payload size.
* **Tailscale GPU Roster & Grimoire Sync (`sync_memory`, `sync_grimoire_collective`)**: Auto-discovers live Ollama models on your local or Tailscale GPU node and exports signed memory deltas.
* **Standardized Workflow Guides (`get_workflow_guide`)**: Built-in step-by-step blueprints for `feature_delivery`, `arena_tournament`, `safe_refactor`, `ui_design_critic`, and `component_vault`.

### 🛠️ Standalone High-Leverage & Orchestrator Tools
In addition to the 4 pillars, `cmp` exposes direct high-leverage helpers for zero-friction agent execution:
* `cmp_preflight`: Full system health check (license tier, SQLite DB size, local/Tailscale Ollama connectivity, and Merkle root integrity).
* `execute_and_bound_cmd` & `bound_shell_output`: Executes shell commands (`cargo test`, `npm test`) and bounds stdout/stderr in Rust before returning to the LLM.
* `sync_memory`, `record_research`, `query_research`: Direct shortcuts to the synchronization and research engines.
* **6 Specialist Orchestrator Aliases**: `orchestrate_code_search`, `orchestrate_refactor_and_fix`, `orchestrate_security_audit`, `orchestrate_memory_and_context`, `orchestrate_spec_and_test`, and `orchestrate_full_repo_audit`.

---

## 📜 Open-Source Grimoire Algorithmica: Contract-Driven High-Level Algorithms

The **Grimoire Algorithmica** is an open-source, contract-verified collective repository of optimal algorithms for high-level languages (**Python, TypeScript, Go, Dart, Rust**). Instead of paying cloud LLMs to repeatedly write boilerplates from scratch, agents pull verified, benchmarked algorithms from local SQLite memory in **<2ms**.

```
+---------------------------------------------------------------------------------------------------+
|                            THE GRIMOIRE GAUNTLET HARVESTING PIPELINE                              |
+---------------------------------------------------------------------------------------------------+
|  [Agent Submission] -> [5 Anti-Cheat Sentinels] -> [Air-Gapped Sandbox] -> [SQLite Collective DB] |
|   (Untrusted Code)      (AST & Asymptotic Curve)   (MicroVM / Container)    (Signed HMAC Delta)   |
+---------------------------------------------------------------------------------------------------+
```

### 🎯 10 Built-In High-Level Algorithmic Contracts
1. **`spatial_kd_tree`** ($K$-Dimensional spatial partitioning, nearest neighbor, range radius)
2. **`consistent_hashing`** (Virtual node ring, zero-rebalance key distribution, Ketama-style)
3. **`bloom_filter`** (Zero-false-negative probabilistic set membership, murmur3/siphash)
4. **`lru_cache`** ($O(1)$ Doubly-linked hash map with deterministic capacity eviction)
5. **`rate_limiter_token_bucket`** (High-throughput token bucket with sub-millisecond replenishment)
6. **`aho_corasick`** (Multi-pattern dictionary substring matching with failure transitions)
7. **`tarjan_scc`** (Strongly Connected Components in directed graphs via DFS low-link)
8. **`suffix_automaton`** (Linear-time directed acyclic word graph for substring queries)
9. **`hyperloglog`** (Distinct count cardinality estimation with 64-bit harmonic mean)
10. **`dijkstra_indexed_heap`** (Shortest path using indexed binary min-heap with decrease-key)

### 🛡️ 5 Anti-Cheat Sentinels & The 3-Strikes Ban System
To protect the collective from LLM gaming, hallucinated shortcuts, and malicious exploits, submissions must survive **5 verification sentinels**:
* **AST Security Firewall**: Blocks banned namespaces and dangerous primitives (`os`, `sys`, `subprocess`, `socket`, `child_process`, `fs`, `eval`, `exec`).
* **Reflection & Environment Tampering Interception**: Detects `getattr()`, `__subclasses__()`, `globals()`, and dynamic scope introspection.
* **Assertion & Test Runner Anti-Monkey-Patching**: Blocks overriding test frameworks (`unittest.TestCase.assert...`, `jest.fn`).
* **Static Hardcoding & Lookup Table Detection**: Intercepts lookup tables masquerading as computation.
* **Multi-Scale Asymptotic Curve Fitting ($N=10 \to 100,000$)**: Executes inputs across increasing magnitudes; submissions claiming $O(1)$ or $O(N \log N)$ that scale at $O(N^2)$ are disqualified.
* **3-Strikes Quarantine**: Honest bugs receive 0 strikes; deliberate AST evasion or test tampering incurs +1 strike, with permanent dual-fingerprint quarantine (**Client IP + Ed25519 Public Key**) at Strike 3.

---

## ⚙️ Multi-Client Setup Guide

### Automatic Setup (Recommended)
Once `cmp` is installed, run:
```bash
cmp install --all
```
This automatically detects and configures **Claude Desktop**, **Claude Code CLI**, **Cursor**, **Windsurf**, **VS Code (Roo Code / Cline)**, and **Google Antigravity**.

### Manual Client Configuration
If you prefer to edit your MCP configuration files manually:

#### Claude Desktop (`~/Library/Application Support/Claude/claude_desktop_config.json` on macOS or `%APPDATA%\Claude\claude_desktop_config.json` on Windows)
```json
{
  "mcpServers": {
    "CodeMemoryPrime": {
      "command": "cmp",
      "args": []
    }
  }
}
```

#### Cursor (`~/.cursor/mcp.json`) & Windsurf (`~/.codeium/windsurf/mcp_config.json`)
```json
{
  "mcpServers": {
    "CodeMemoryPrime": {
      "command": "cmp",
      "args": []
    }
  }
}
```

#### Google Antigravity (`~/.gemini/antigravity/mcp_config.json`)
```json
{
  "mcpServers": {
    "CodeMemoryPrime": {
      "command": "cmp",
      "args": []
    }
  }
}
```

#### Claude Code CLI
```bash
claude mcp add CodeMemoryPrime -- cmp
```

---

## 💻 CLI Reference

```bash
cmp                      # Start MCP stdio JSON-RPC server (default)
cmp --operator           # Start 6-tool zero-FUSE Matrix Operator MCP gateway (MIT Core + custom TOML/stdio MCPs)
cmp --code-mode          # Start 2-tool Code Mode gateway (cmp_discover + cmp_batch)
cmp serve                # Start MCP stdio JSON-RPC server (explicit alias)
cmp install [--all]      # Auto-detect and configure Claude, Cursor, Windsurf, VS Code & Antigravity
cmp install --dry-run    # Preview IDE configuration changes without writing files
cmp status               # Inspect binary path, SQLite DB, Grimoire contracts & IDE wiring
cmp preflight            # Run full system preflight & cryptographic Merkle integrity audit
cmp sync-memory [URL]    # Sync local/Tailscale Ollama GPU model roster & export delta snapshot
cmp research [KEYWORD]   # Query recorded research papers, video analyses & architecture upgrades
cmp --help               # Show CLI usage summary
```

---

## 🛠️ Building from Source

CodeMemoryPrime is written in pure Rust with bundled SQLite (`rusqlite` bundled feature) and requires zero external system libraries:

```bash
# 1. Clone repository
git clone https://github.com/kichikubeihei/CodeMemoryPrime.git
cd CodeMemoryPrime

# 2. Build ultra-optimized release binary (ThinLTO, abort panic, stripped symbols)
cargo build --release

# 3. Wire into all detected AI editors
./target/release/cmp install --all

# 4. Run the test suite
cargo test
```

---

## 📊 CodeMemoryPrime (Core) vs. CodeMemoryPrime-Pro

| Capability | CodeMemoryPrime (Core) | CodeMemoryPrime-Pro |
| :--- | :---: | :---: |
| **4-Pillar Consolidated MCP Architecture (`cmp_search`, `cmp_architect`, `cmp_audit`, `cmp_system`)** | ✅ | ✅ |
| **Sub-10ms AST Knowledge Graph, Hybrid RRF Search & Git-Diff Incremental Indexing** | ✅ | ✅ |
| **Architectural Complexity Radar (`complexity_radar`, `file_metrics`) & Route Tracer** | ✅ | ✅ |
| **Solution & Failure Memory Vaults (SHA-256 HMAC + Merkle Integrity)** | ✅ | ✅ |
| **Open-Source Grimoire Algorithmica (10 Contracts + 5 Anti-Cheat Sentinels)** | ✅ | ✅ |
| **Turn-1 Session Handoffs, Observation Timeline & Research Vault** | ✅ | ✅ |
| **Rust Token Killer (`execute_and_bound_cmd`, `bound_shell_output`) & Anti-Slop Pruning** | ✅ | ✅ |
| **UI Design Studio, A11y / Zero-CLS Auditor & Adversarial Test Generation** | ✅ | ✅ |
| **1-Command Universal IDE Auto-Installer (`cmp install --all` & `scripts/install.sh`)** | ✅ | ✅ |
| **Tailscale / Local $0.00 Ollama GPU Roster Discovery (`sync_memory`)** | ✅ | ✅ |
| **Matrix Operator 6-Meta-Tool Progressive Disclosure (`--operator` — zero FUSE, custom TOML/stdio MCP bridging)** | ✅ *(Core + custom TOML/MCP)* | ✅ *(+39 signed cartridges & HTTP MCP)* |
| **24 Free Cartridges (`core`, `core.onboarding`, `ai.neuralese`, Retro packs, Grimoire free tier)** | ✅ *(MIT packs)* | ✅ |
| **15 Pro Cartridges + Automated `core.onboarding` Raw-MCP Converter + 434 Pro Grimoire Spells** | ❌ | ✅ |
| **Offline CNSA 2.0 Hybrid Post-Quantum Keys (`CMP-PQ1-` Ed25519 + NIST FIPS 204 ML-DSA-87)** | ❌ | ✅ |
| **Bifrost Dual-Brain Semantic Codec (`bifrost-wire` — 70–85% Cloud Token Compression via Local GPU)** | ❌ | ✅ |
| **Bifrost Shorthand Transpiler (`bifrost-dsl` — Zero-Token `!SM` / `!PIPE` / `!WAL` Compiler & Split-Screen TUI)** | ❌ | ✅ |
| **24/7 Autonomous Knowledge Gardener (`cmp-gardener` — Background AST Indexing, Dead-End Pruning & Test Synthesis)** | ❌ | ✅ |
| **AgentShell Asymmetric Cockpit (`agentshell` — Flight Recorder, Error Slicer & Local Persona Bank)** | ❌ | ✅ |
| **Accelerated CSA-Doc Shorthand Pipeline & Batch Video/URL Distillation (`cmp-ingest`)** | ❌ | ✅ |
| **Headless Autonomous Worktree Execution Daemon (`cmp-worker`) & Firstmate Worktrees** | ❌ | ✅ |
| **Spynel Real-Time Web Mission Control UI (`cmp-control` on Port 7799)** | ❌ | ✅ |
| **Cross-Terminal Multi-Agent Swarm Event Bus & Automated Cloudflare R2 / Mesh Daemon** | ❌ | ✅ |
| **Low-Level C-ABI (`grimoire.h`), BVH/SPSC SIMD Headers & Dynamic Exploit Verification** | ❌ | ✅ |

> 🌐 **Explore CodeMemoryPrime & Pro at [codememoryprime.com](https://codememoryprime.com)**

---

## 🆕 What's New (`v1.2.0` — Dec 2026)

- **MIT Open Core + Open-Source `cmp --operator`**: Open-source Core (`cmp`, `cmp --operator` 6-tool zero-FUSE progressive disclosure with custom TOML/stdio MCP bridging, `bifrost-neuralese`, scripts, and all 24 Free Cartridges) is licensed under the **MIT License** with unlimited personal & commercial use.
- **Prebuilt 5-Platform Releases, `npx codememory-prime`, & `core.onboarding`**: Native SHA-256 verified archives on GitHub Releases (`Linux x86_64/aarch64`, `macOS arm64/x86_64`, `Windows x86_64`), Homebrew formula (`Formula/cmp-pro.rb`), dry-run-first `npx codememory-prime@1.2.0`, and auto-mounted `core.onboarding` for zero-friction hardware scanning and raw-MCP-to-cartridge conversion across `39` signed public cartridges (`111` tools, `527` idle `cl100k_base` tokens).
- **Bifrost-Neuralese (`crates/bifrost-neuralese`, `src/neuralese_wire.rs`)**: Compact pure-Rust `CMP1` binary wire & IR representation for low-overhead structural context exchange with lossless fallback on nested objects.
- **Fail-Closed Memory Integrity & Stealth Unicode Guard (`src/memory_integrity.rs`)**: Fail-closed `audit_all_memory_at` rejecting missing/`NULL` `integrity_hash` entries, full stealth Unicode tag (`U+E0001..E007F`) / isolate / Variation Selector injection detection, file HMAC manifests (`compute_file_hmac_manifest`, `diff_memory_file_manifest`), and monotonic checkpoint checks.
- **Portable Configuration & Cross-Repo Audit (`cmp home-audit`)**: Dynamic `OLLAMA_HOST` fallback (`http://localhost:11434`) in `model_router.rs` and portable workspace defaults (`--workspace .`).

---

## 📜 License

- **CodeMemoryPrime Open Core (`cmp`, `cmp --operator`, `bifrost-neuralese`, scripts, and the 24 Free Cartridges)**: Licensed under the permissive **[MIT License](LICENSE)** — unlimited personal, open-source, academic, and commercial use.
- **CodeMemoryPrime-Pro (`cmp-pro` commercial distribution)**: Adds 15 Pro cartridges, 434 Pro Grimoire spells, `bifrost-wire`/`bifrost-dsl`, autonomous daemons, and offline CNSA 2.0 hybrid post-quantum keys (`CMP-PQ1-`), licensed commercially via **[codememoryprime.com](https://codememoryprime.com)** (support: `support@codememoryprime.com`).

(C) 2026 Digital Agitation / CodeMemoryPrime Contributors.
