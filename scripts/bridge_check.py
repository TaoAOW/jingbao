# -*- coding: utf-8 -*-
"""织桥（阶段 A）逐条验收：读 JSON、驱动二进制、比对。

分工（任务书 5·A1）
====================

    Rust 二进制   只按命令行参数算一局，把结果打成一行 JSON
    本脚本        只读 `docs/bridge-cases.json` 里的期望值，逐条比对

于是「业务代码偷偷把答案写死」在结构上做不到：二进制根本没打开过这份 JSON。

用法
====

    python scripts/bridge_check.py                # 用 target/debug 里的可执行文件
    python scripts/bridge_check.py --bin PATH     # 指定可执行文件
    python scripts/bridge_check.py --rebuild      # 先 cargo build 再跑
    python scripts/bridge_check.py -v             # 打印每个用例的原始输出

退出码：0 = 全部通过；1 = 有失败；2 = 环境问题（找不到二进制 / JSON）。
"""

import argparse
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
CASES = os.path.join(ROOT, "docs", "bridge-cases.json")
PREFIX = "BRIDGE "


def find_bin(explicit):
    if explicit:
        return explicit
    for rel in (
        os.path.join("target", "debug", "jingbao.exe"),
        os.path.join("target", "debug", "jingbao"),
    ):
        p = os.path.join(ROOT, rel)
        if os.path.exists(p):
            return p
    # 项目把 target 放在 E:\cargo-target\jingbao（见 .cargo/config.toml）
    for rel in (
        r"E:\cargo-target\jingbao\debug\jingbao.exe",
        "/e/cargo-target/jingbao/debug/jingbao",
    ):
        if os.path.exists(rel):
            return rel
    return None


def run_bin(binary, args, verbose):
    proc = subprocess.run(
        [binary] + args,
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=180,
    )
    out = proc.stdout.decode("utf-8", "replace")
    if verbose:
        print(out)
        err = proc.stderr.decode("utf-8", "replace")
        if err.strip():
            print(err)
    for line in out.splitlines():
        if line.startswith(PREFIX):
            return json.loads(line[len(PREFIX):])
    raise RuntimeError(
        "二进制没有输出 %r 行（退出码 %d）\nstdout:\n%s\nstderr:\n%s"
        % (PREFIX, proc.returncode, out[-2000:], proc.stderr.decode("utf-8", "replace")[-2000:])
    )


def side_of(x):
    """井的 x 坐标 → 侧别。局部坐标里 −2 是左井、15 是右井。"""
    return "L" if x < 0 else "R"


def case_argv(name, setup, case):
    p = dict(setup)
    p.update({k: v for k, v in case.items() if k in setup})
    h = case.get("h", 0)
    rock = p["rock_inclusive"]
    args = [
        "--bridge-case",
        "--name", name,
        "--h", str(h),
        "--cold", str(p["cold"]),
        "--feedback", "1" if p["feedback"] else "0",
        "--water", str(p["water_per_bank"]),
        "--rock", ",".join(str(v) for v in (rock[0][0], rock[0][1], rock[1][0], rock[1][1])),
        "--requests", str(case.get("requests", 12)),
    ]
    for req, text in sorted(case.get("before_request", {}).items(), key=lambda kv: int(kv[0])):
        # 形如 "withdraw water at (15,2)" / "restore water at (15,2)"
        words = text.replace("(", " ").replace(")", " ").replace(",", " ").split()
        action = words[0]
        nums = [int(w) for w in words if w.lstrip("-").isdigit()]
        x = nums[0] if nums else 15
        args += ["--event", "%s:%s:%s" % (req, action, side_of(x))]
    return args


def compare(label, got, want, problems):
    if got != want:
        problems.append("%s：期望 %r，实际 %r" % (label, want, got))


def main():
    # 控制台统一走 UTF-8，免得 Windows 代码页把中文打成乱码。
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=None)
    ap.add_argument("--rebuild", action="store_true")
    ap.add_argument("-v", "--verbose", action="store_true")
    ns = ap.parse_args()

    if ns.rebuild:
        cmd = ["cargo", "build", "--locked", "--bin", "jingbao"]
        print("$", " ".join(cmd))
        subprocess.run(cmd, cwd=ROOT, check=True)

    binary = find_bin(ns.bin)
    if not binary:
        print("找不到可执行文件：先跑 `cargo build --locked --bin jingbao` 或用 --bin 指定")
        return 2
    if not os.path.exists(CASES):
        print("找不到验收数据：%s" % CASES)
        return 2
    with open(CASES, "r", encoding="utf-8") as f:
        data = json.load(f)

    print("二进制：%s" % binary)
    print("验收数据：%s（version %s）" % (CASES, data.get("version")))
    failures = 0

    # ---------------- 1. 仿射与拱形 ----------------
    print("\n[1] 仿射与拱形（--bridge-affine）")
    got = run_bin(binary, ["--bridge-affine"], ns.verbose)
    problems = []
    want_affine = data["affine_checks"]
    if len(got["affine"]) != len(want_affine):
        problems.append("affine 条数不同")
    else:
        for w, g in zip(want_affine, got["affine"]):
            compare("affine p=%s" % (w["p"],), {"p": g["p"], "left": g["left"], "right": g["right"]}, w, problems)
    want_arch = {c["h"]: c["y_by_x_1_to_12"] for c in data["cases"] if "y_by_x_1_to_12" in c}
    for row in got["arch"]:
        if row["h"] in want_arch:
            compare("arch h=%d" % row["h"], row["y"], want_arch[row["h"]], problems)
    print("  %s" % ("通过" if not problems else "失败"))
    for p in problems:
        print("    ✗ %s" % p)
    failures += len(problems)

    # ---------------- 2. 时钟 ----------------
    print("\n[2] 脉线时钟（--bridge-clock）")
    problems = []
    got = run_bin(binary, ["--bridge-clock", "--take", str(len(data["clock"]["expected_request_substeps"]))], ns.verbose)
    compare("取样点上升沿的物理子步", got["requests_at"], data["clock"]["expected_request_substeps"], problems)
    compare("每线拍几个子步", got["substeps_per_wire"], data["clock"]["substeps_per_wire_step"], problems)
    print("  %s" % ("通过" if not problems else "失败"))
    for p in problems:
        print("    ✗ %s" % p)
    failures += len(problems)

    # ---------------- 3. 物料/几何用例 ----------------
    print("\n[3] 物料与几何用例（--bridge-case）")
    setup = data["setup"]
    for case in data["cases"]:
        name = case["name"]
        env = case.get("expected", {})
        got = run_bin(binary, case_argv(name, setup, case), ns.verbose)
        problems = []
        for key in ("ok", "fail", "ice", "water", "cold", "q", "k", "blocked_target"):
            if key in env:
                compare(key, got[key], env[key], problems)
        if "trace" in env:
            compare("trace", got["trace"], env["trace"], problems)
        if "q_after" in env:
            compare("q_after", got["q_after"], env["q_after"], problems)
        if "y_by_x_1_to_12" in case:
            compare("y_by_x", got["y_by_x"], case["y_by_x_1_to_12"], problems)
        if not got.get("balanced", True):
            problems.append("守恒断言失败（水/冷量/冰账不平）")
        status = "通过" if not problems else "失败"
        print("  %-26s %s  ok=%-2s 剩水=%-2s 冰=%-2s k=%s" % (
            name, status, got["ok"], got["water"], got["ice"], got["k"]))
        for p in problems:
            print("    ✗ %s" % p)
        failures += len(problems)

    # ---------------- 4. 逐拍表 ----------------
    print("\n[4] h=2 逐拍表（--bridge-case --h 2 --trace）")
    problems = []
    got = run_bin(
        binary,
        ["--bridge-case", "--name", "trace_arch_2", "--h", "2", "--requests",
         str(len(data["trace_arch_2"])), "--trace"],
        ns.verbose,
    )
    cols = data["trace_arch_2_columns"]
    want_rows = data["trace_arch_2"]
    got_rows = []
    for line in got.get("csv", []):
        cells = line.split(",")
        row = dict(zip(
            ["request", "cause", "substep", "wire_step", "q_before", "q_after", "side",
             "source_x", "source_y", "target_x", "target_y", "result", "water", "cold",
             "k_left", "k_right"],
            cells,
        ))
        got_rows.append([
            int(row["request"]), row["side"], int(row["source_x"]), int(row["source_y"]),
            int(row["target_x"]), int(row["target_y"]), int(row["q_after"]), int(row["cold"]),
        ])
    compare("逐拍行数", len(got_rows), len(want_rows), problems)
    for i, (g, w) in enumerate(zip(got_rows, want_rows)):
        compare("第 %d 拍（列 %s）" % (i + 1, ",".join(cols)), g, w, problems)
    print("  %s" % ("通过" if not problems else "失败"))
    for p in problems:
        print("    ✗ %s" % p)
    failures += len(problems)

    print("\n==== %s ====" % ("全部通过" if failures == 0 else "有 %d 项失败" % failures))
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
