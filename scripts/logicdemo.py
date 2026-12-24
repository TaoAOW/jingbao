# -*- coding: utf-8 -*-
"""逻辑门示范场 —— 一块**离线验过**的电路板
==========================================

「示范场」这个按钮存在的理由和预制件一样：**手画的精度撑不住规则**。
一个半加器要 13×11 格、两条路严格等长、门格正好落在三岔口，手画十分钟
还九成会错，而错了只表现成「它不亮」。

所以示范场把「时钟 / 与门 / 异或门 / 半加器」四块电路一次铺好、当场通电：

    时钟（环）      一个光点永远绕圈 —— 这就是时钟，也是电源
    与门            环里漏出的脉冲分两路**等长**汇进赤铜 → 进位每次响
    异或门          同一张形状只接一路 → 单来出 1，证明「同时到才灭」
    半加器          时钟同时喂 A、B（等长）→ 1+1=10：进位闪、和常灭

半加器那张图和 `logicworks.py` 第 8 条断言**逐格同一张**（只是平移过），
所以它不是「看起来像」，是「算出来真值表全对」。其余三块在下面的
`_selftest()` 里离线跑真值表 —— 和预制件是同一句承诺：**给的是笔，不是结果**。

接线（60_arrays.py）拿到 cells 后写进世界、记墨、走和平常完全一样的
`_seal_chips` 通电流程 —— 写进去的是真材料，一样会被火烧、被酸蚀、被挖断。
"""

import logicworks as lw

# ---------------------------------------------------------------------------
# 形状
# ---------------------------------------------------------------------------

#: 每个电路的名字 → 构建函数（返回 (cells, kinds)，相对坐标，之后平移）
BUILDERS = {}


def _shift(cells, dx, dy):
    return {(x + dx, y + dy) for x, y in cells}


def _shift_kinds(kinds, dx, dy):
    return {(x + dx, y + dy): v for (x, y), v in kinds.items()}


def _clock():
    """时钟：10×5 的银线环。光点永远绕圈。"""
    return lw.rect_outline(0, 0, 9, 4), {}


def _and_gate():
    """与门：脉冲从环右上角漏出，到 (14,4) 分上下两路，**等长**汇进赤铜。

    两边同时到 → 门格看到 2 个光点 → 亮；只到一边 → 熄灭。
    所以输出每次响，都是「两路同时到了」的证明。
    """
    cells = lw.rect_outline(0, 0, 9, 4)      # 时钟
    cells |= lw.hline(10, 14, 4)             # 引线
    cells |= {(14, 3), (15, 3), (14, 5), (15, 5)}   # 上下两路 + 汇入口
    cells |= {(15, 4)}                        # 门格（赤铜）
    cells |= lw.hline(16, 21, 4)             # 输出
    kinds = {(15, 4): "and"}
    return cells, kinds


def _xor_gate():
    """异或门：同一张形状，但**只接一路**输入。

    单来出 1 —— 和旁边「两边同时到才亮」的与门摆在一起，
    一眼就能看出「门就是那一格换成了别的金属」。
    """
    cells = lw.rect_outline(0, 0, 9, 4)
    cells |= lw.hline(10, 14, 4)
    cells |= {(14, 3), (15, 3)}
    cells |= {(15, 4)}
    cells |= lw.hline(16, 21, 4)
    kinds = {(15, 4): "xor"}
    return cells, kinds


def _half_adder_shifted(dx, dy):
    """半加器 —— 与 logicworks.py 第 8 条断言**逐格同一张图**，只平移 (dx, dy)。"""
    c = set()
    c |= lw.hline(0, 8, 0)            # A 横线
    c |= lw.hline(0, 8, 12)           # B 横线
    c |= lw.vline(1, 5, 4)            # A 下探
    c |= lw.vline(7, 11, 4)           # B 上探
    c |= lw.vline(1, 5, 8)            # A 第二支下探
    c |= lw.vline(7, 11, 8)           # B 第二支上探
    c |= lw.hline(5, 6, 6)            # 和 的输出
    c |= lw.hline(9, 10, 6)           # 进位 的输出
    c |= {(4, 6), (8, 6)}             # 两个门格
    k = {(4, 6): "xor", (8, 6): "and"}
    return _shift(c, dx, dy), _shift_kinds(k, dx, dy)


def _half_adder():
    """半加器 + 时钟供电：脉冲从环右上角漏出，沿一条竖线送到三岔口，
    再分两路**等长**（各 6 竖 + 7 横）喂进 A、B。

    两个 1 同时到 → 异或看到 2 个 → 和常灭；与看到 2 个 → 进位每次响。
    这就是 1+1=10。
    """
    cells = lw.rect_outline(0, 0, 9, 3)      # 时钟（10×4）
    cells |= lw.hline(10, 12, 3)             # 漏出口
    cells |= lw.vline(4, 16, 12)             # 下行柱
    cells |= {(13, 16)}                       # 三岔口
    # A 支必须先横走一格再上：否则 A 支（x=13）会和下行柱（x=12）**并排贴在一起**，
    # 柱里的光点路过时把 A 支整条照亮 —— 并排导线会串线，A 会比 B 早 12 拍到门。
    cells |= {(14, 16)}
    cells |= lw.vline(10, 15, 14)            # A 支（上，x=14）
    cells |= lw.hline(15, 20, 10)            # A → 半加器 A 输入 (20,10)
    cells |= lw.vline(17, 22, 13)            # B 支（下）
    cells |= lw.hline(14, 20, 22)            # B → 半加器 B 输入 (20,22)
    ha_cells, ha_kinds = _half_adder_shifted(20, 10)
    cells |= ha_cells
    return cells, ha_kinds


BUILDERS["clock"] = _clock
BUILDERS["and"] = _and_gate
BUILDERS["xor"] = _xor_gate
BUILDERS["half_adder"] = _half_adder

#: 整块板子：每块电路摆在哪个相对位置（竖着排，块之间空 3 行不连通）
BOARD = [
    ("clock", (0, 0)),
    ("and", (0, 8)),
    ("xor", (0, 17)),
    ("half_adder", (0, 26)),
]

#: 矿脉（门）→ 元素名；银线是默认
MAT_OF = {"wire": "wire", "and": "gate_and", "xor": "gate_xor"}


def board():
    """四块电路的 [(名称, cells, kinds)]，相对坐标。"""
    out = []
    for name, (dx, dy) in BOARD:
        cells, kinds = BUILDERS[name]()
        out.append((name, _shift(cells, dx, dy), _shift_kinds(kinds, dx, dy)))
    return out


def cells_of(name):
    """单块电路（调试 / 测试用）。"""
    cells, kinds = BUILDERS[name]()
    return cells, kinds


def stamp(w, ox, oy):
    """把整块板子写进世界，返回 [(x, y, 元素名)]（供接线方记墨）。

    和预制件一个语义：直接盖下去，写的是真材料，会覆盖原格。
    """
    out = []
    for _name, cells, kinds in board():
        for (x, y) in sorted(cells):
            mat = MAT_OF.get(kinds.get((x, y), "wire"), "wire")
            wx, wy = ox + x, oy + y
            if w.in_bounds(wx, wy):
                w.set(wx, wy, mat)
                out.append((wx, wy, mat))
    return out


# ---------------------------------------------------------------------------
# 离线自检：这四条过了，按钮铺出来的东西才敢说「会亮」
# ---------------------------------------------------------------------------

def _pulses(cells, kinds, st, probe_cell, ticks):
    bits = lw.probe(cells, kinds, st, probe_cell[0], probe_cell[1], ticks)
    return lw.count_pulses(bits)


def _selftest():
    ok = [0, 0]

    def check(name, cond, extra=""):
        ok[0 if cond else 1] += 1
        print(("  ok   " if cond else "  FAIL ") + name + ("  " + extra if extra else ""))

    # ---- 1. 时钟：光点恒为 1 个，永远在转 ----
    cells, kinds = cells_of("clock")
    st = lw.seed(cells, sorted(cells)[0])
    head_counts = {len(lw.heads(s)) for s in lw.run(cells, kinds, st, 120)}
    check("时钟：光点数量恒为 1", head_counts == {1}, str(head_counts))

    # ---- 2. 与门：等长双输入 → 输出每次响 ----
    cells, kinds = cells_of("and")
    st = lw.seed(cells, sorted(cells)[0])
    n = _pulses(cells, kinds, st, (21, 4), 180)
    check("与门：双输入等长，输出会响", n >= 1, "%d 响" % n)
    # 反例：把下路剪断 → 与门永不亮（同时到是硬条件）
    cut = cells - {(14, 5), (15, 5)}
    n2 = _pulses(cut, kinds, st, (21, 4), 180)
    check("与门：剪断一路就不再响（同时到是硬条件）", n2 == 0, "%d 响" % n2)

    # ---- 3. 异或门：单输入 → 输出会响 ----
    cells, kinds = cells_of("xor")
    st = lw.seed(cells, sorted(cells)[0])
    n = _pulses(cells, kinds, st, (21, 4), 180)
    check("异或门：单输入，输出会响", n >= 1, "%d 响" % n)

    # ---- 4. 半加器：1+1=10 —— 进位响、和常灭 ----
    cells, kinds = cells_of("half_adder")
    st = lw.seed(cells, sorted(cells)[0])
    carry = _pulses(cells, kinds, st, (30, 16), 300)
    total = _pulses(cells, kinds, st, (26, 16), 300)
    check("半加器：进位会响（1+1 → 进位 1）", carry >= 1, "%d 响" % carry)
    check("半加器：和常灭（两个 1 同时到 → 异或 0）", total == 0, "%d 响" % total)

    print("\n通过 %d，失败 %d" % (ok[0], ok[1]))
    return 0 if ok[1] == 0 else 1


if __name__ == "__main__":
    raise SystemExit(_selftest())
