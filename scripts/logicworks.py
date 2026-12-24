# -*- coding: utf-8 -*-
"""脉线 —— 用阵材算东西
========================

这个模块只干一件事：**让一根线里的「一个点」跑起来，并且按拓扑互相影响**。

三条规则（WireWorld，1987，已知图灵完备）：

    1. 光点 → 余烬
    2. 余烬 → 静线
    3. 静线 → 光点，当且仅当邻居里光点的个数**落在这一格矿脉的阈值内**

三种矿脉，三个阈值 —— 这就是全部的「门」：

    ==========  ==========  ===========================================
    矿脉         阈值        等价于
    ==========  ==========  ===========================================
    银线 wire    1 ~ 2       导线；两条汇进来时**合成一个**继续走（或）
    赤铜 gate_and  恰好 2     两个同时到才亮（与）；只来一个，那个点就熄灭
    玄铁 gate_xor  恰好 1     两个同时到反而**都不亮**（异或）
    ==========  ==========  ===========================================

为什么要加那两种矿脉
--------------------
纯 WireWorld 的三条规则里，「恰好 1 或 2」这一条会把「与」和「异或」
一起焊死：它分不清「来了一个」和「来了两个」。要搭出它们，
得用几十格的精巧几何（延迟线、二极管、交叉），玩家是画不出来的。

而**阈值落在材质上**之后，「门」从一个复杂图形退化成**一格不同颜色的金属**：
红铜那格要两个才亮，玄铁那格来了两个反而灭。
玩家画的是「这里换成赤铜」，不是「这里画一个与门」——门是被材料定义出来的，
不是被菜单定义出来的。这比 WireWorld 更适合一个**要用手画**的游戏。

（代价：它不再是原版 WireWorld，所以我不能引用那个图灵完备的证明。
但阈值规则里 `wire` 取 1~2 时和原版一致，而原版是完备的 ——
也就是说这套系统**至少不比 WireWorld 弱**。）

为什么更新可以只算「光点附近」
------------------------------
一条线可能有几千格，但每一 tick 只有光点和余烬会变，而静线只可能被
它邻居里的光点点亮。所以：

    frontier = 光点 ∪ 余烬 ∪ 光点的邻居

在这之外一格都不会变。一次更新只跟**点的数量**有关，与线有多长无关 ——
一个 500 格的环形振荡器和一个 12 格的，开销一样。

数据表示
--------
* `cells`：这块芯片里所有的导体格（落阵时定下来，之后不变）
* `kinds`：**稀疏字典**，只记非银线的格：`{格: "and"}` / `{格: "xor"}`
  （静线是默认值，不占地方）
* `state`：**稀疏字典**，只记非静线的格：`{格: 1}` = 光点，`{格: 2}` = 余烬
  一条没在跑的线，`state` 是空的。
"""

WIRE = 0
HEAD = 1
TAIL = 2

#: 矿脉 → (最少几个光点邻居才亮, 最多几个)
THRESH = {
    "wire": (1, 2),
    "and": (2, 2),
    "xor": (1, 1),
}

_NB4 = ((1, 0), (-1, 0), (0, 1), (0, -1))


def nbrs(p):
    x, y = p
    return ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1))


def step(cells, kinds, state):
    """推进一 tick，返回新的 state。纯函数：不改入参，不认识「世界」。"""
    heads = [p for p, s in state.items() if s == HEAD]

    # 谁可能被点亮：光点周围的静线（只统计相邻光点的个数 —— 这是一次投票）。
    cand = {}
    for h in heads:
        for nb in nbrs(h):
            if nb in cells and state.get(nb, WIRE) == WIRE:
                cand[nb] = cand.get(nb, 0) + 1

    new = {}
    # 规则 1：光点一律变成余烬（先留一 tick 的痕，再灭）
    for h in heads:
        new[h] = TAIL

    # 规则 3：票数落在自己的阈值里才亮
    for p, cnt in cand.items():
        lo, hi = THRESH.get(kinds.get(p, "wire"), (1, 2))
        if lo <= cnt <= hi:
            new[p] = HEAD

    # 规则 2：上一 tick 的余烬变回静线 —— 也就是「不写进 new」。
    return new


def heads(state):
    return {p for p, s in state.items() if s == HEAD}


def run(cells, kinds, state, ticks):
    out = [dict(state)]
    for _ in range(ticks):
        state = step(cells, kinds, state)
        out.append(dict(state))
    return out


# ---------------------------------------------------------------------------
# 造形状
# ---------------------------------------------------------------------------

def hline(x0, x1, y):
    a, b = (x0, x1) if x0 <= x1 else (x1, x0)
    return {(x, y) for x in range(a, b + 1)}


def vline(y0, y1, x):
    a, b = (y0, y1) if y0 <= y1 else (y1, y0)
    return {(x, y) for y in range(a, b + 1)}


def rect_outline(x0, y0, x1, y1):
    """一圈边。环 = 延迟线 = 一个点会在里面一直转。"""
    out = set()
    for x in range(x0, x1 + 1):
        out.add((x, y0))
        out.add((x, y1))
    for y in range(y0, y1 + 1):
        out.add((x0, y))
        out.add((x1, y))
    return out


def ports(cells):
    return [p for p in cells if sum(1 for nb in nbrs(p) if nb in cells) == 1]


def junctions(cells):
    return [p for p in cells if sum(1 for nb in nbrs(p) if nb in cells) >= 3]


def probe(cells, kinds, state, x, y, n):
    """某一格接下来 n tick 的波形（0/1 列表）。"""
    out = []
    for _ in range(n):
        out.append(1 if state.get((x, y)) == HEAD else 0)
        state = step(cells, kinds, state)
    return out


def seed(cells, p):
    """在 `p` 点着第一个光点，**并在它身后留一格余烬**。

    这一步是必须的，而且踩过：只放一个光点、身后不留余烬，
    它两边的静线都会看到「1 个光点邻居」→ 同时被点亮 → **原地分裂成两个**，
    一个顺时针一个逆时针，跑半圈之后迎头撞上，然后整条环就空了。
    症状是「环形振荡器转两圈就停」。

    补上身后那一格余烬之后，它才是一个正经的、单向跑的电子 ——
    因为再往后那一格是余烬，不是静线，不会被点亮。
    """
    for nb in nbrs(p):
        if nb in cells:
            return {p: HEAD, nb: TAIL}
    return {p: HEAD}


def count_pulses(bits):
    """波形里响了几次（把连续的 1 合成一次）。"""
    n = 0
    for i, b in enumerate(bits):
        if b and (i == 0 or not bits[i - 1]):
            n += 1
    return n


# ---------------------------------------------------------------------------
# 一块芯片（跑在世界里的那层）
# ---------------------------------------------------------------------------

#: 矿脉 → 落回世界时用的元素名
MAT_OF = {"wire": "wire", "and": "gate_and", "xor": "gate_xor",
          "lamp": "lamp", "piston": "piston"}

#: 所有属于「逻辑」的元素名（含两个运行态）
LOGIC_NAMES = {"wire", "gate_and", "gate_xor", "spark", "tail", "lamp", "piston"}

#: 每几个 tick 推进一步。60 tick/s ÷ 3 = 20 Hz —— 看起来是「跑得很快」，不是瞬移。
PERIOD = 3


class Chip(object):
    """一块落成之后的电路。

    和 `arrayworks.Array` 最大的不同：**它不消耗自己**。
    阵要改世界（把蒸汽变水、把火吃掉），所以要付材料；芯片只让线在
    两个状态之间来回，世界的账一点没动 —— 所以它守恒、它免费、它可以一直跑。

    这也是这个世界的一条规律：**改造世界的法术会烧自己，只是搬运信息的不会。**
    """

    def __init__(self, cells, kinds):
        self.cells = set(cells)
        self.kinds = dict(kinds)         # 格 -> "and" / "xor"（银线不记）
        self.state = {}                  # 格 -> 1 光点 / 2 余烬（稀疏）
        self.age = 0
        self.ticks = 0
        self.dead = False
        self.reason = ""
        self.period = PERIOD
        self.max_heads = 0
        #: 活塞一共推了多少格（给日志和 UI 看「这台机器真的在干活」）。
        self.pushes = 0

    # -- 世界 ------------------------------------------------------------

    def seed(self, w):
        """通电：点着第一个光点。

        **选点很讲究**：不能随便挑一格。小机器里最上面那格是活塞（一个死胡同），
        在那儿点火，光点一步就走进了余烬、然后熄灭 —— 整台机器一次都不会动。
        所以起点取**度数最高**的那一格（拐角 / 三岔口 / 环上的格），
        它至少有两条路可走；平手时取坐标最小的，保证可复现。
        """
        best = None
        best_d = -1
        for p in self.cells:
            d = sum(1 for nb in nbrs(p) if nb in self.cells)
            if d > best_d or (d == best_d and (best is None or p < best)):
                best_d = d
                best = p
        if best is None:
            return
        self.state = seed(self.cells, best)
        self.repaint(w, {})

    def name_of(self, p, s):
        """某格在某个状态下应该是什么元素名。"""
        v = s.get(p)
        if v == HEAD:
            return "spark"
        if v == TAIL:
            return "tail"
        return MAT_OF.get(self.kinds.get(p, "wire"), "wire")

    def repaint(self, w, prev):
        """把 state 和 prev 的差写进世界 —— **只写变了的格**。

        一条电路一次更新通常只有 2~6 格变化，所以这一步几乎不花钱；
        要是每 tick 把整条线重写一遍，500 格的电路就会把预算吃光。
        """
        for p in set(prev) | set(self.state):
            a = self.name_of(p, prev)
            b = self.name_of(p, self.state)
            if a != b:
                w.set(p[0], p[1], b)

    def add_cells(self, cells, kinds, w):
        """把新落地的一块**接到**这块芯片上。

        这是「用预制件搭电路」的关键：时钟、导线、门都是一小块一小块放下去的，
        如果每块各算一块芯片，它们永远互不相干 —— 玩家就永远拼不出一个电路。

        通电只在它现在没在跑时给一次：已经转起来的电路不该因为接了一段新线
        又被打进一个新点（那会变成两个电子在环里迎头相撞）。
        """
        self.cells |= set(cells)
        self.kinds.update(kinds)
        if not self.state:
            self.seed(w)

    def tick(self, w):
        if self.dead:
            return 0
        self.age += 1
        if self.age % self.period:
            return 0
        prev = self.state
        self.state = step(self.cells, self.kinds, prev)
        self.repaint(w, prev)
        self._devices(w, prev)
        self.ticks += 1
        n = len(heads(self.state))
        if n > self.max_heads:
            self.max_heads = n
        return n

    # -- 器件：一个比特怎么变成世界里的一件事 ----------------------------

    def _devices(self, w, prev):
        """找出**这一 tick 刚被点亮的**器件格，让它们做事。

        为什么器件不走 `step()`：`step` 是纯函数（不碰世界），
        而灯要往空气里撒光屑、活塞要推一格东西 —— 那是**写世界**。
        把它留在 `Chip` 这一层，纯规则和副作用就还分得开。
        """
        for p, s in self.state.items():
            if s != HEAD or prev.get(p) == HEAD:
                continue
            kind = self.kinds.get(p)
            if kind == "lamp":
                self._lamp(w, p)
            elif kind == "piston":
                self._piston(w, p, prev)

    def _lamp(self, w, p):
        """灯：往四周的空气里撒一把光屑。

        `lumen` 带 lifetime（20 tick 后自己变回空气），所以灯是「亮一下」，
        不是永久照亮 —— 一个脉冲对应一次闪光，一串脉冲会闪成一串。
        """
        x, y = p
        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)):
            n = w.get(x + dx, y + dy)
            if n == "air":
                w.set(x + dx, y + dy, "lumen")

    def _piston(self, w, p, prev):
        """活塞：把正前方那一格往前推一格，方向**由来路决定**。

        没有单独的「朝上活塞 / 朝右活塞」——方向等于「信号从哪边来」。
        这样只要换布线就能改方向，不用换材料，也不用给活塞加一个朝向字段。
        """
        x, y = p
        src = None
        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            if prev.get((x + dx, y + dy)) == HEAD:
                src = (dx, dy)
                break
        if src is None:
            return
        # **推的方向是「背离来路」**，不是「朝向来路」。
        # 这一条我一开始写反了：`target = p + src` 正好是信号来那一格，
        # 于是活塞永远在推自己的导线。而因为那时还没有测试能跑起来，
        # 反了也不会报错 —— 只是「活塞没反应」。
        d = (-src[0], -src[1])
        tx, ty = x + d[0], y + d[1]              # 正前方
        bx, by = x + d[0] * 2, y + d[1] * 2      # 再前一格
        thing = w.get(tx, ty)
        if thing == "air" or w.get(bx, by) != "air":
            return
        w.set(bx, by, thing)
        w.set(tx, ty, "air")
        self.pushes += 1

    def verify(self, w):
        """线被挖断/换掉了？把那些格剔掉（不炸 —— 剪断线是正常操作）。"""
        bad = [p for p in self.cells if w.get(p[0], p[1]) not in LOGIC_NAMES]
        for p in bad:
            self.cells.discard(p)
            self.state.pop(p, None)
            self.kinds.pop(p, None)
        if not self.cells:
            self.dead = True
            self.reason = "线断了"


# ---------------------------------------------------------------------------
# 离线自测：这五条过了，才谈得上「能算」
# ---------------------------------------------------------------------------

def _merge_gate(kind):
    """造一个二合一的三叉：两个输入 → 中间那个「门」格 → 一个输出。

        输入A ──┐
                ├── (门格) ──── 输出
        输入B ──┘
    """
    cells = set()
    cells |= hline(1, 4, 5)          # 输入 A
    cells |= hline(1, 4, 7)          # 输入 B
    cells |= {(5, 5), (5, 6), (5, 7)}  # 汇
    cells |= hline(6, 11, 6)         # 输出
    kinds = {}
    if kind != "wire":
        kinds[(5, 6)] = kind
    return cells, kinds


def _selftest():
    ok = [0, 0]

    def check(name, cond, extra=""):
        ok[0 if cond else 1] += 1
        print(("  ok   " if cond else "  FAIL ") + name + ("  " + extra if extra else ""))

    # ---- 1. 直线上一个点会走 ----
    cells = hline(0, 9, 0)
    st = {(0, 0): HEAD}
    path = [next(iter(heads(s)), None) for s in run(cells, {}, st, 9)]
    check("直线：点是往前走的",
          path[:5] == [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0)], str(path[:5]))

    # ---- 2. 环 = 振荡器（记忆）----
    ring = rect_outline(0, 0, 5, 5)
    st = seed(ring, (2, 0))          # 顶边上点着，身后留余烬 → 单向跑
    states = run(ring, {}, st, len(ring))
    seen = {len(heads(s)) for s in states}
    check("环：点一直在，数量恒为 1", seen == {1}, str(seen))
    check("环：走完一圈回到原点",
          heads(states[len(ring)]) == {(2, 0)},
          str(heads(states[len(ring)])))

    # ---- 2b. 只放一个光点会**分裂**（这就是为什么必须 seed）----
    st_bad = {(2, 0): HEAD}
    states_bad = run(ring, {}, st_bad, 8)
    check("反例：只放光点会分裂成两个",
          max(len(heads(s)) for s in states_bad) == 2,
          str(max(len(heads(s)) for s in states_bad)))

    # ---- 3. 或：任一路来都能出去 ----
    cells, kinds = _merge_gate("wire")
    out = {(11, 6)}
    a = {(1, 5): HEAD}
    b = {(1, 7): HEAD}
    # 单路
    n1 = count_pulses(probe(cells, kinds, a, 11, 6, 20))
    n2 = count_pulses(probe(cells, kinds, b, 11, 6, 20))
    # 两路（同时）
    both = dict(a); both.update(b)
    n3 = count_pulses(probe(cells, kinds, both, 11, 6, 20))
    check("或：只有 A / 只有 B 都出 1", n1 == 1 and n2 == 1, "%d / %d" % (n1, n2))
    check("或：AB 同时到，合成 1 个出去", n3 == 1, str(n3))

    # ---- 4. 与：两个同时才出 ----
    cells, kinds = _merge_gate("and")
    n1 = count_pulses(probe(cells, kinds, a, 11, 6, 20))
    n3 = count_pulses(probe(cells, kinds, both, 11, 6, 20))
    check("与：只来 A，不出", n1 == 0, str(n1))
    check("与：AB 同时，出 1", n3 == 1, str(n3))

    # ---- 5. 异或：单来出 1，同来出 0 ----
    cells, kinds = _merge_gate("xor")
    n1 = count_pulses(probe(cells, kinds, a, 11, 6, 20))
    n3 = count_pulses(probe(cells, kinds, both, 11, 6, 20))
    check("异或：只来 A，出 1", n1 == 1, str(n1))
    check("异或：AB 同时，出 0", n3 == 0, str(n3))

    # ---- 6. 触发不了的东西就真的不亮（阈值是硬的）----
    cells, kinds = _merge_gate("and")
    lone = {(2, 5): HEAD}
    n = count_pulses(probe(cells, kinds, lone, 11, 6, 20))
    check("与门：单路传过去也不会偷跑", n == 0, str(n))

    # ---- 7. 芯片界面：跑一圈，世界里的材料一个不多一个不少 ----
    class W(object):
        def __init__(self):
            self.c = {}

        def set(self, x, y, name):
            self.c[(x, y)] = name

        def get(self, x, y):
            return self.c.get((x, y), "air")

    ring = rect_outline(0, 0, 5, 5)
    w = W()
    chip = Chip(ring, {})
    chip.seed(w)
    for _ in range(len(ring) * PERIOD):
        chip.tick(w)
    check("芯片：跑完一圈之后线上仍只有一个光点",
          sum(1 for v in w.c.values() if v == "spark") == 1,
          str(sum(1 for v in w.c.values() if v == "spark")))
    check("芯片：格子总数没变（守恒：只换状态，不造不灭）",
          len(w.c) == len(ring) and all(k in ring for k in w.c), str(len(w.c)))

    # ---- 8. 半加器：一个能「算」的东西 ----
    #
    #   A ─┬─────────────┐
    #      │             ├─ 玄铁 ─→ 和
    #      └── 赤铜 ─→ 进位
    #   B ─┴─────────────┘
    #
    # 两路各分成两条（三叉口会自然分叉），分别汇到异或门和与门。
    # 对称布线保证两路同时到达 —— 这就是「等长布线」，数字电路的老规矩。
    def half_adder():
        c = set()
        c |= hline(0, 8, 0)            # A 横线
        c |= hline(0, 8, 12)           # B 横线
        c |= vline(1, 5, 4)            # A 下探
        c |= vline(7, 11, 4)           # B 上探
        c |= vline(1, 5, 8)            # A 第二支下探
        c |= vline(7, 11, 8)           # B 第二支上探
        c |= hline(5, 6, 6)            # 和 的输出
        c |= hline(9, 10, 6)           # 进位 的输出
        c |= {(4, 6), (8, 6)}          # 两个门格
        k = {(4, 6): "xor", (8, 6): "and"}
        return c, k

    cells, kinds = half_adder()
    SUM, CARRY = (6, 6), (10, 6)

    def run_ha(inject_a, inject_b):
        st = {}
        if inject_a:
            st[(0, 0)] = HEAD
        if inject_b:
            st[(0, 12)] = HEAD
        n1 = count_pulses(probe(cells, kinds, st, SUM[0], SUM[1], 40))
        # 必须重新算一遍：probe 不会改 st，但状态是随时间走的
        st = {}
        if inject_a:
            st[(0, 0)] = HEAD
        if inject_b:
            st[(0, 12)] = HEAD
        n2 = count_pulses(probe(cells, kinds, st, CARRY[0], CARRY[1], 40))
        return n1, n2

    table = [(0, 0, 0, 0), (1, 0, 1, 0), (0, 1, 1, 0), (1, 1, 0, 1)]
    good = 0
    for a, b, want_s, want_c in table:
        s, c_ = run_ha(a, b)
        if s == want_s and c_ == want_c:
            good += 1
        else:
            print("      半加器 %d+%d → 和 %d 进位 %d（要 %d,%d）"
                  % (a, b, s, c_, want_s, want_c))
    check("半加器：四行真值表全对", good == 4, "%d/4" % good)

    # ---- 9. 小机器：环 → 线 → 灯 + 活塞，活塞把沙反复抛起来 ----
    #
    # 这条是端到端的：形状取自 `prefabs.MACHINE`（和玩家按 P 放下的那一块**同一份数据**），
    # 所以它测的不是「我另写的一段」，而是「玩家真的会拿到的那台机器」。
    import prefabs as pf
    cells = {}
    for dy, row in enumerate(pf.MACHINE["rows"]):
        for dx, ch in enumerate(row):
            mat = pf.MACHINE["legend"].get(ch)
            if mat:
                cells[(dx, dy)] = mat
    logic = {p: n for p, n in cells.items() if n in ("wire", "lamp", "piston")}
    kinds = {}
    for p, n in logic.items():
        if n == "lamp":
            kinds[p] = "lamp"
        elif n == "piston":
            kinds[p] = "piston"
    wm = W()
    for (x, y), n in cells.items():
        wm.set(x, y, n)
    chip = Chip(set(logic), kinds)
    chip.seed(wm)
    for _ in range(600):
        chip.tick(wm)
    check("机器：活塞真的推动了东西", chip.pushes > 0, "pushes=%d" % chip.pushes)
    check("机器：沙还在（没被推丢）", any(v == "sand" for v in wm.c.values()))

    print("\n通过 %d，失败 %d" % (ok[0], ok[1]))
    return 0 if ok[1] == 0 else 1


if __name__ == "__main__":
    raise SystemExit(_selftest())
