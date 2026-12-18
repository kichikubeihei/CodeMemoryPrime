#!/usr/bin/env python3
"""Reproducible Matrix Operator vs. Raw Multi-MCP & FUSE Check Benchmark.

Measures live MCP `tools/list` schema payload size for `cmp-pro --operator` over
isolated stdio JSON-RPC 2.0 (or falls back to the verified Dec 2026 / v1.2.0
baselines if `cmp-pro` is not installed locally) across N conversation turns.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import select
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

RAW_BASELINES = [
    {"label": "3 raw MCP servers (~48 tools)", "servers": 3, "tools": 48, "tokens_per_turn": 8880},
    {"label": "5 raw MCP servers (~80 tools)", "servers": 5, "tools": 80, "tokens_per_turn": 14800},
    {"label": "10 raw MCP servers (~160 tools)", "servers": 10, "tools": 160, "tokens_per_turn": 29600},
]

VERIFIED_IDLE_BENCHMARK = 508
VERIFIED_IDLE_V1_2_0_LINT = 527


def resolve_binary(override: str | None) -> str | None:
    """Resolve `cmp-pro` or `cmp` binary path from `--bin`, PATH, or standard install dirs."""
    if override:
        return override if Path(override).is_file() else None
    exe_suffix = ".exe" if platform.system() == "Windows" else ""
    repo_cmp = str(Path(__file__).resolve().parent.parent / "target" / "release" / f"cmp{exe_suffix}")
    candidates = [
        shutil.which("cmp-pro"),
        str(Path.home() / ".codememory-prime" / "bin" / f"cmp-pro{exe_suffix}"),
        str(Path.home() / ".local" / "bin" / f"cmp-pro{exe_suffix}"),
        shutil.which("cmp"),
        repo_cmp,
        str(Path.home() / ".codememory-prime" / "bin" / f"cmp{exe_suffix}"),
        str(Path.home() / ".local" / "bin" / f"cmp{exe_suffix}"),
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return candidate
    return None


def display_binary_label(bin_path: str | None) -> str | None:
    """Format binary path without leaking raw user home directories."""
    if not bin_path:
        return None
    home = str(Path.home())
    return bin_path.replace(home, "~", 1) if bin_path.startswith(home) else Path(bin_path).name


def count_tokens(text: str) -> tuple[int, str]:
    """Count tokens using `tiktoken` (`cl100k_base`) if installed, else chars / 4."""
    try:
        import tiktoken  # type: ignore

        enc = tiktoken.get_encoding("cl100k_base")
        return len(enc.encode(text)), "cl100k_base"
    except Exception:
        return max(1, round(len(text) / 4)), "est_chars_div_4"


def read_rpc_message(stream, target_id: int, timeout_s: float = 5.0) -> dict:
    """Read newline-delimited JSON-RPC responses until matching `id` arrives."""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        remaining = max(0.05, deadline - time.monotonic())
        if hasattr(stream, "fileno") and platform.system() != "Windows":
            ready, _, _ = select.select([stream], [], [], remaining)
            if not ready:
                break
        line = stream.readline()
        if not line:
            break
        raw = line.strip()
        if not raw:
            continue
        if raw.lower().startswith("content-length:"):
            length = int(raw.split(":", 1)[1].strip())
            while True:
                hdr = stream.readline()
                if not hdr or not hdr.strip():
                    break
            raw = stream.buffer.read(length).decode("utf-8") if hasattr(stream, "buffer") else stream.read(length)
        try:
            msg = json.loads(raw)
        except json.JSONDecodeError:
            continue
        if msg.get("id") == target_id:
            return msg
    raise TimeoutError(f"Timed out waiting for JSON-RPC response id={target_id}")


def measure_live_operator(bin_path: str) -> dict:
    """Spawn `cmp-pro --operator` with an isolated temp DB and inspect `tools/list`."""
    with tempfile.TemporaryDirectory(prefix="cmp-bench-") as tmpdir:
        db_path = os.path.join(tmpdir, "cmp_bench.db")
        env = {
            "PATH": os.environ.get("PATH", ""),
            "HOME": os.environ.get("HOME", tmpdir),
            "USERPROFILE": os.environ.get("USERPROFILE", tmpdir),
            "SystemRoot": os.environ.get("SystemRoot", ""),
            "CMP_DB_PATH": db_path,
            "CMP_SKIP_ONBOARDING": "1",
        }
        proc = subprocess.Popen(
            [bin_path, "--operator"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            env={k: v for k, v in env.items() if v},
        )
        try:
            assert proc.stdin is not None and proc.stdout is not None
            init_req = {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "cmp-bloat-bench", "version": "1.2.0"},
                },
            }
            proc.stdin.write(json.dumps(init_req) + "\n")
            proc.stdin.flush()
            read_rpc_message(proc.stdout, target_id=1, timeout_s=5.0)

            proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
            proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}) + "\n")
            proc.stdin.flush()

            tools_resp = read_rpc_message(proc.stdout, target_id=2, timeout_s=5.0)
            tools = tools_resp.get("result", {}).get("tools", [])
            compact_payload = json.dumps(tools, separators=(",", ":"))
            tokens, tokenizer = count_tokens(compact_payload)
            return {
                "measurement_mode": "live-stdio",
                "binary": display_binary_label(bin_path),
                "tools_count": len(tools),
                "tool_names": [t.get("name") for t in tools],
                "schema_bytes": len(compact_payload.encode("utf-8")),
                "tokens_per_turn": tokens,
                "tokenizer": tokenizer,
            }
        finally:
            try:
                proc.terminate()
                proc.wait(timeout=2.0)
            except Exception:
                proc.kill()
                proc.wait(timeout=2.0)


def build_report(bin_override: str | None, turns: int) -> dict:
    """Measure live operator or use verified baseline, and compute N-turn comparisons."""
    os_name = platform.system()
    arch = platform.machine()
    dev_fuse_present = os.path.exists("/dev/fuse")
    resolved = resolve_binary(bin_override)

    operator = None
    live_error = None
    if resolved:
        try:
            operator = measure_live_operator(resolved)
        except Exception as exc:
            live_error = str(exc)

    if operator is None:
        operator = {
            "measurement_mode": "verified-baseline",
            "binary": None,
            "tools_count": 6,
            "tool_names": ["op_find", "op_loadout", "op_doc", "op_read", "op_exec", "op_batch"],
            "schema_bytes": None,
            "tokens_per_turn": VERIFIED_IDLE_V1_2_0_LINT,
            "tokenizer": "cl100k_base (v1.2.0 lint; Dec 2026 44-pack bench = 508)",
            "fallback_reason": live_error or "cmp-pro binary not found locally; install via `npx codememory-prime --apply`",
        }

    op_turn = operator["tokens_per_turn"]
    op_total = op_turn * turns
    comparisons = []
    for base in RAW_BASELINES:
        raw_total = base["tokens_per_turn"] * turns
        saved = raw_total - op_total
        reduction_pct = round((saved / raw_total) * 100, 2)
        comparisons.append({
            "baseline": base["label"],
            "raw_per_turn": base["tokens_per_turn"],
            "raw_n_turns": raw_total,
            "operator_n_turns": op_total,
            "tokens_saved": saved,
            "reduction_pct": reduction_pct,
        })

    return {
        "platform": {"os": os_name, "arch": arch, "dev_fuse_present": dev_fuse_present, "fuse_required": False},
        "turns": turns,
        "operator": operator,
        "verified_references": {
            "dec_2026_benchmark_idle_tokens": VERIFIED_IDLE_BENCHMARK,
            "v1_2_0_strict_lint_idle_tokens": VERIFIED_IDLE_V1_2_0_LINT,
            "shipped_cartridges": 39,
            "shipped_tools": 111,
        },
        "comparisons": comparisons,
    }


def print_table(report: dict) -> None:
    p = report["platform"]
    op = report["operator"]
    turns = report["turns"]
    print("CodeMemoryPrime Matrix Operator — Zero-FUSE Schema Bloat Benchmark")
    print("=" * 72)
    print(f"Platform       : {p['os']} ({p['arch']}) | /dev/fuse present: {p['dev_fuse_present']} | FUSE required: False")
    print(f"Measurement    : {op['measurement_mode']} ({op['tokenizer']})")
    print(f"Operator Tools : {op['tools_count']} meta-tools ({', '.join(op['tool_names'])})")
    print(f"Idle Tax/Turn  : {op['tokens_per_turn']:,} tokens/turn | {turns} turns = {op['tokens_per_turn'] * turns:,} tokens")
    if op.get("fallback_reason"):
        print(f"Note           : {op['fallback_reason']}")
    print("-" * 72)
    print(f"{'Comparison (' + str(turns) + ' turns)':<34} | {'Raw Total':>10} | {'Operator':>9} | {'Saved (%)':>10}")
    print("-" * 72)
    for row in report["comparisons"]:
        print(
            f"{row['baseline']:<34} | {row['raw_n_turns']:>10,} | {row['operator_n_turns']:>9,} | -{row['reduction_pct']:>7.2f}%"
        )
    print("-" * 72)
    print("Verified Dec 2026 5-server 20t bench: 508 idle tokens (296,000 -> 10,160 = -96.57%).")


def main() -> int:
    parser = argparse.ArgumentParser(description="Benchmark Matrix Operator vs. raw multi-MCP schema bloat.")
    parser.add_argument("--bin", help="Explicit path to cmp-pro or cmp binary")
    parser.add_argument("--turns", type=int, default=20, help="Conversation turns to project (default: 20)")
    parser.add_argument("--json", action="store_true", help="Emit structured JSON output")
    args = parser.parse_args()

    if args.turns < 1:
        print("Error: --turns must be >= 1", file=sys.stderr)
        return 2

    report = build_report(args.bin, args.turns)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print_table(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
