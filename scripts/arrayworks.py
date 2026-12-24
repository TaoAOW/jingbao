# -*- coding: utf-8 -*-
"""阵法学 —— 一个「画出来的法术」是怎么成立的
==============================================

这个模块只做三件事，而且**不 import 内核**（`scripts/arrayworks.py` 可以被
单独的 Python 进程直接跑测试，见文件末尾的 `_selftest`）：

1. **看图**：把一堆被画出来的格子，切成若干块，算出每块的图特征
   （连通分量 / 端点 / 环数 / 内部格比例）。
2. **分型**：按图特征给这块东西定一个「阵的种类」。
3. **运行**：每一座阵在 tick 里做什么、吃哪一格墨、什么时候散、什么时候炸。

为什么不用「像素模板匹配」
--------------------------
模板匹配只认**一模一样**的图案：玩家手一抖、笔宽差一格、旁边溅了滴水，
整座阵就废了。而《Noita》式的乐趣来自「玩家真的在画东西」，
所以这里认的是**拓扑**，不是像素：

    闭环、没有端点、内部格很少        → 环阵（凝）
    三个以上端点、没有环              → 岔阵（拒）
    两个端点、没有环                  → 线阵（引）
    其余                              → 废阵（当场烧掉，给玩家一个明确的"不行"）

拓扑对笔宽不敏感，但**对线宽有反应**：宽笔一画，内部格比例上去，
环阵就退化成废阵 —— 「画粗一点」在这里不是美术选择，是参数。

四条物理规则（不是设定，是这张图本身的必然）
--------------------------------------------
1. **只认 4 连通。** 对角相接的两格之间**有缝**，缝不漏法力。所以阵必须正交。
2. **线宽即载流。** 单格宽的阵载流 1，粗一格就多载一点 —— 因为相邻格越多，
   一次能同时搬运的东西越多（见 `features().width`）。
3. **闭环才能自持。** 有环 = 能把自己搬出去的东西搬回来；没环 = 一次性。
4. **尖角是损耗。** 这里没有显式实现：宽笔画的转角一定产生内部格，
   内部格多 → 分型降级。**几何上的丑，就是数值上的弱**。

阵材与载流
----------
载流倍率写在 `INK` 里（玩法数值），不在元素表里（材质物理）。
盐不在 `INK` 里 —— 所以它在阵里是一个**断点**，这正是它的用处。
"""

import math

# ---------------------------------------------------------------------------
# 常量：改平衡只改这里
# ---------------------------------------------------------------------------

#: 阵材 → 载流倍率。**不在这里面的都不是阵材**（哪怕它带 array 标签）。
INK = {
    "cinnabar": 1.0,   # 朱砂：标准，稳定
    "mercury": 3.0,    # 水银：三倍，但会流（形状自己会垮）
    "inkblood": 2.0,   # 血墨：两倍，但 15 秒后自己变灰
}

#: 有 array 标签、但不载流的材料。它们在阵里是**断点**。
INSULATOR = {"salt"}

#: 咒材。用它画出来的东西不是阵，是一道**咒**。
CURSE = {"curse_ink"}

#: 追光用的材料（跑在马灯位置上的那一点亮）
CHASE_MAT = "spark"

#: 一座阵至少要有多少格墨才算数。小于这个数 = 手滑，不是画阵。
MIN_CELLS = 14

#: 检测外来破坏时，允许「不是墨但也不是危险物」的格子（比如空气、水）。
#: 只有 fire / lava / acid / ash 这几种才触发反噬 —— 理由见 `Array.verify`。
HOSTILE = {"fire", "lava", "acid", "ash"}

#: 每次激活吃掉的墨格数（按载流倍率放大后的基准）。
EAT_PER_ACT = 1.0

#: 一座阵每多少个 tick 激活一次（60Hz → 10 次/秒）。
PERIOD = 6

#: 同时存在的阵上限。超了最老的散掉 —— 别让玩家画满整张地图。
MAX_ARRAYS = 12

#: 「差一口气」的容差：两个端点在这么多格以内，就当作闭合。
#:
#: 手画的圈**永远不会**在像素上完美接上。要求严丝合缝，等于让玩家
#: 反复擦掉重画，而失败原因（差一个对角）肉眼根本看不出来。
#: 所以世界替他把最后那几格补上 —— 补的是墨，不是免费的法力。
CLOSE_GAP = 3


# ---------------------------------------------------------------------------
# 图特征
# ---------------------------------------------------------------------------

_NB4 = ((1, 0), (-1, 0), (0, 1), (0, -1))


def flood(cells):
    """把格子集合按 **4 连通** 切成若干连通块。

    4 连通不是随手选的：对角相接的两格中间是**穿不过去的**，
    所以从物理上它们就不是一条线。这条规矩直接决定了「画阵要正交」。
    """
    remaining = set(cells)
    out = []
    while remaining:
        seed = remaining.pop()
        comp = {seed}
        stack = [seed]
        while stack:
            x, y = stack.pop()
            for dx, dy in _NB4:
                nb = (x + dx, y + dy)
                if nb in remaining:
                    remaining.discard(nb)
                    comp.add(nb)
                    stack.append(nb)
        out.append(comp)
    return out


def features(cells):
    """算一块格子的图特征。纯几何，不看材料。"""
    n = len(cells)
    if n == 0:
        return {"n": 0, "ends": [], "junctions": [], "cycles": 0,
                "interior": 0.0, "width": 0.0, "bbox": (0, 0, 0, 0)}

    deg = {}
    edges = 0
    for (x, y) in cells:
        d = 0
        for dx, dy in _NB4:
            nb = (x + dx, y + dy)
            if nb in cells:
                d += 1
                # 每条边只数一次：只从字典序小的一端数
                if nb > (x, y):
                    edges += 1
        deg[(x, y)] = d

    ends = [p for p, d in deg.items() if d == 1]
    junctions = [p for p, d in deg.items() if d >= 3]
    # 连通图：环数 = 边 - 点 + 1。环 = 能自持的结构。
    cycles = edges - n + 1
    # 内部格 = 四邻都是自己。单格宽的笔画一个都没有；
    # 一坨实心块全是内部格。这是「线宽」最便宜的度量。
    interior = sum(1 for d in deg.values() if d == 4) / float(n)

    xs = [p[0] for p in cells]
    ys = [p[1] for p in cells]
    area = (max(xs) - min(xs) + 1) * (max(ys) - min(ys) + 1)
    # 填充率：1 格宽的回路，面积/格数很大；实心块接近 1。
    sparse = n / float(area) if area else 0.0

    # 两个端点之间的曼哈顿距离 —— 「差几格就闭合了」
    gap = None
    if len(ends) == 2:
        (ax, ay), (bx, by) = ends
        gap = abs(ax - bx) + abs(ay - by)

    return {
        "n": n,
        "ends": ends,
        "junctions": junctions,
        "cycles": cycles,
        "interior": interior,
        "width": 2.0 * edges / float(n) if n else 0.0,
        "bbox": (min(xs), min(ys), max(xs), max(ys)),
        "fill": sparse,
        "gap": gap,
    }


def classify(f, strict=True):
    """按图特征定阵的种类。返回 "ring" / "ward" / "line" / "junk"。

    `strict=False` 用在「运行中重新分型」：那时候墨已经被吃掉几格，
    形状会短暂不完美，标准放宽一点，避免阵自己把自己判死。
    """
    if f["n"] < MIN_CELLS:
        return "junk"
    thin = f["interior"] <= (0.28 if strict else 0.45)
    near = f["gap"] is not None and f["gap"] <= CLOSE_GAP

    if f["cycles"] >= 1 and not f["ends"] and thin:
        return "ring"
    # 「差一口气」也算闭合：两端离得够近就是圈，不是线。
    if near and thin and len(f["ends"]) == 2:
        return "ring"
    if len(f["ends"]) >= 3 and f["cycles"] == 0 and thin:
        return "ward"
    if len(f["ends"]) == 2 and f["cycles"] == 0:
        return "line"
    return "junk"


#: 分型 → 给玩家看的中文名
KIND_NAME = {
    "ring": "环阵·凝",
    "ward": "岔阵·拒",
    "line": "线阵·引",
    "junk": "废阵",
}


# ---------------------------------------------------------------------------
# 一座阵
# ---------------------------------------------------------------------------

class Array(object):
    """一座已经落成的阵。

    它自己**不认识世界**：`cells` 是它记得自己长在哪，
    真实世界由调用方（钩子）每 tick 传 `w` 进来。这样这个类可以离线测。
    """

    def __init__(self, kind, cells, mats, center):
        self.kind = kind
        self.cells = set(cells)          # 落阵时的全部格子
        #: (x, y) → 落阵时那一格的元素名（用来判断「是不是我被人动了」）
        self.mats = dict(mats)
        self.center = center             # (cx, cy) 几何中心，浮点
        self.alive = set(cells)          # 还活着的格子（被自己吃掉的不算）
        self.age = 0
        self.dead = False
        self.reason = ""
        self.done = 0                    # 干了多少活（凝了多少格 / 灭了多少火 / 搬了多少格）
        self.reported = False            # 第一次干活时上报一次（日志里留个 WORK）
        self.period = PERIOD
        self._last_kind_check = 0
        # 追光：一个亮点沿着笔画跑。**纯视觉**，不参与任何判定 ——
        # 但没有它，一座阵在画面里就是一圈静止的红线，看不出「它是活的」。
        self._order = perimeter_order(cells)
        self._chase_i = 0
        self._chase_prev = None

    # -- 便利 ------------------------------------------------------------

    @property
    def n(self):
        return len(self.alive)

    def load(self):
        """载流倍率：取阵里**最弱**的那种墨（串联取最窄段）。"""
        vals = [INK.get(self.mats.get(p, ""), 0.0) for p in self.alive]
        return min(vals) if vals else 0.0

    # -- 世界侧的操作 ----------------------------------------------------

    def _chase(self, w):
        """让一点亮光沿阵的笔画跑一圈。纯视觉，两格写入。

        这是「炫」里最便宜的一条：一座 200 格的环，静止时是一条红线，
        有追光时是一台**在转的机器**。而且它沿着 `perimeter_order` 走，
        所以是贴着笔画跑的，不会在图形内部乱跳。
        """
        prev = self._chase_prev
        if prev is not None and prev in self.alive:
            w.set(prev[0], prev[1], self.mats.get(prev, "cinnabar"))
        if not self._order:
            return
        self._chase_i = (self._chase_i + 5) % len(self._order)
        p = self._order[self._chase_i]
        if p in self.alive:
            w.set(p[0], p[1], CHASE_MAT)
            self._chase_prev = p
        else:
            self._chase_prev = None

    def _eat(self, w, count=1):
        """吃掉 `count` 格墨（变成灰）。从离中心最远的那一格开始吃。

        为什么要从最远开始：阵的「用旧」应该看得见 —— 先从外圈掉，
        中间那点还亮着，玩家能一眼读出「这座阵快没了」。
        """
        eaten = 0
        for _ in range(count):
            if not self.alive:
                break
            far = max(self.alive,
                      key=lambda p: abs(p[0] - self.center[0]) + abs(p[1] - self.center[1]))
            self.alive.discard(far)
            w.set(far[0], far[1], "ash")
            eaten += 1
        return eaten

    def _dissolve(self, w, reason):
        """停下来 —— **但不销毁剩下的墨**。

        为什么不像反噬那样把墨烧成灰：一座阵「形散了」有两种原因，
        一是用到只剩半圈（那就该没了），二是玩家擦掉了一格想改。
        后者如果直接把整座阵烧成灰，玩家就再也不敢碰自己的阵了。
        所以这里只让它失效，墨留在原地 —— 修好再按 G 就能重新落阵，
        「补阵」于是成了一条正常玩法，而不是惩罚。
        """
        self.dead = True
        self.reason = reason

    def verify(self, w, ids):
        """查「是不是有人动了我」。

        规则只有一条：**变成 fire / lava / acid / ash 才算被打**。
        被玩家用画笔擦掉（变空气）不算 —— 那是他在拆自己的东西，
        拆自己画的阵还要炸他，只会让人不敢用笔。

        返回 True = 已经炸了。
        """
        ink_ids = {ids[n] for n in INK if n in ids}
        for (x, y) in list(self.alive):
            cur = w.get_id(x, y)
            if cur in ink_ids:
                continue
            name = w.name_of(cur)
            if name == CHASE_MAT:
                # 追光自己写上去的那一格，不是破坏
                continue
            if name in HOSTILE or name in INSULATOR or name in INK:
                # 被换成别的阵材/盐 = 结构被改了，也算破坏
                self._backfire(w)
                return True
            # 空气 / 水 / 沙 之类：温和移除，不追究
            self.alive.discard((x, y))
        if not self.alive:
            self.dead = True
            self.reason = "墨尽"
        return False

    def _backfire(self, w):
        """反噬：阵眼那一块炸开。"""
        cx, cy = int(self.center[0]), int(self.center[1])
        for dy in range(-3, 4):
            for dx in range(-3, 4):
                if dx * dx + dy * dy > 10:
                    continue
                if w.get(cx + dx, cy + dy) == "air":
                    w.set(cx + dx, cy + dy, "fire")
        self.dead = True
        self.reason = "反噬"

    # -- 每 tick ---------------------------------------------------------

    def tick(self, w, ids):
        """推进一次。返回本 tick 干了多少活（0 = 没动）。"""
        if self.dead:
            return 0
        self.age += 1
        if self.age % 30 == 0:
            if self.verify(w, ids):
                return 0
        if self.age % max(2, int(self.period)) != 0:
            return 0
        if not self.alive:
            self.dead = True
            self.reason = "墨尽"
            return 0

        # 追光先跑 —— 即使这一 tick 没活干，阵看起来也是在转的。
        self._chase(w)

        # 只看「还剩多少墨」，**不再重新分型**。
        #
        # 这里原来每激活一次都重新 `classify`，本意是「阵会随着使用而掉级」。
        # 实测它是个致命 bug：环阵只要被吃掉**一格**，闭环就断成一条链，
        # 重新分型立刻变成「线阵」→ 和自己不符 → 形散。
        # 于是一座 242 格的环阵，第一次干活之后 0.4 秒就散了。
        #
        # 现在：形状在落阵那一刻定死，之后只按墨量衰减。
        # 「用旧」仍然看得见（从外圈一格一格变成灰），但不会因为自己用掉一格
        # 就把自己判死 —— 消耗品的死法应该是「用完了」，不是「用了一次」。
        f = features(self.alive)
        if f["n"] < MIN_CELLS:
            self._dissolve(w, "墨尽")
            return 0

        gain = self.load()
        work = 0
        if self.kind == "ring":
            work = self._act_ring(w, f)
        elif self.kind == "ward":
            work = self._act_ward(w, f, gain)
        elif self.kind == "line":
            work = self._act_line(w, f)

        if work:
            self.done += work
            # 干多少活吃多少墨（按载流倍率折算），至少 1 格。
            self._eat(w, max(1, int(math.ceil(EAT_PER_ACT * work / max(0.5, gain)))))
            if not self.alive:
                self.dead = True
                self.reason = "墨尽"
        return work

    # -- 三种效果 --------------------------------------------------------

    def _act_ring(self, w, f):
        """环阵·凝：把附近的蒸汽/烟凝成水。

        为什么是凝水：它是**唯一一条真正闭合的循环** ——
        水灭火变蒸汽，蒸汽被凝回水，水再灭火。世界自己就会转起来，
        阵只是把「凝」这一步加速。没有凭空造物。
        """
        cx, cy = int(self.center[0]), int(self.center[1])
        for r in range(1, 12):
            for (dx, dy) in _ring(r):
                n = w.get(cx + dx, cy + dy)
                if n in ("steam", "smoke"):
                    w.set(cx + dx, cy + dy, "water")
                    return 1
        return 0

    def _act_ward(self, w, f, gain):
        """岔阵·拒：吃掉靠近的火。

        它的强项是**范围**：端点数就是能同时守住的方位（3 端 ≥ 3 个方向）。
        """
        cx, cy = int(self.center[0]), int(self.center[1])
        quota = max(1, int(2 * gain))
        got = 0
        for r in range(1, 13):
            for (dx, dy) in _ring(r):
                if w.get(cx + dx, cy + dy) == "fire":
                    w.set(cx + dx, cy + dy, "air")
                    got += 1
                    if got >= quota:
                        return got
            if got:
                return got
        return got

    def _act_line(self, w, f):
        """线阵·引：把一端外侧的流体，搬到另一端的外侧。

        这就是「引流」：岩浆坑边上画一条线阵，它会把岩浆一路搬到你想让它去的地方。
        只搬液体和气体 —— 搬石头等于凭空做了一台传送带，那就不是法术了。
        """
        ends = f["ends"]
        if len(ends) != 2:
            return 0
        a, b = ends
        oa = _outward(a, self.alive)
        ob = _outward(b, self.alive)
        if oa is None or ob is None:
            return 0
        sx, sy = a[0] + oa[0], a[1] + oa[1]
        tx, ty = b[0] + ob[0], b[1] + ob[1]
        name = w.get(sx, sy)
        if name == "air" or name in INK or name in INSULATOR:
            return 0
        if w.state(name) not in ("liquid", "gas"):
            return 0
        if w.get(tx, ty) != "air":
            return 0
        w.set(tx, ty, name)
        w.set(sx, sy, "air")
        return 1


# ---------------------------------------------------------------------------
# 咒
# ---------------------------------------------------------------------------

class Curse(object):
    """一道咒：**认准一个名字，然后用一圈火从外往里收。**

    它和阵的区别不是形状，是对象：阵改世界（把蒸汽变水），咒只对**某一个存在**收账。
    所以咒不需要知道自己在哪，它需要一个目标 —— 收不到，就烧自己。

    视觉上是这套法术里最直白的一个：一圈火从外圈开始，越收越小，
    收到人身上时炸开。收的过程本身就是在读秒，玩家不用看任何数字。
    """

    PERIOD = 4          # 60/4 = 15 Hz
    SHRINK = 1.1        # 每次收多少格
    STEPS = 20          # 一圈画多少个火点
    MAX_R = 22.0        # 起手半径上限：再大就变成「一片火海」，看不出是「一圈在收」

    def __init__(self, cells, mats, center):
        self.cells = set(cells)
        self.mats = dict(mats)
        self.center = center
        self.alive = set(cells)
        self.age = 0
        self.dead = False
        self.reason = ""
        self.period = self.PERIOD
        self.target = None
        self.locked = False
        self.r = 0.0
        self.done = 0
        self.reported = False

    # -- 认名 ------------------------------------------------------------

    def lock(self, sprites, aim=None):
        """认准离 **aim**（一般是鼠标）最近的那个活物；没给 aim 就用自己中心。

        `sprites` 是 `[(x, y), ...]`。没有活物的话，咒就落在自己身上 ——
        这是有意的：**没人可收，就自己还**。
        """
        ref = aim if aim is not None else self.center
        best = None
        bd = None
        for (x, y) in sprites:
            d = (x - ref[0]) ** 2 + (y - ref[1]) ** 2
            if bd is None or d < bd:
                bd = d
                best = (x, y)
        self.target = best if best is not None else self.center
        xs = [p[0] for p in self.cells]
        ys = [p[1] for p in self.cells]
        span = max(max(xs) - min(xs), max(ys) - min(ys))
        self.r = min(self.MAX_R, max(6.0, span * 0.5 + 3.0))
        self.locked = True

    # -- 世界 ------------------------------------------------------------

    def _eat(self, w):
        if not self.alive:
            return
        far = max(self.alive, key=lambda p: abs(p[0] - self.center[0])
                  + abs(p[1] - self.center[1]))
        self.alive.discard(far)
        w.set(far[0], far[1], "ash")

    def tick(self, w, sprites):
        if self.dead:
            return 0
        if not self.locked:
            self.lock(sprites)
        self.age += 1
        if self.age % self.period:
            return 0
        if not self.alive:
            self.dead = True
            self.reason = "墨尽"
            return 0

        tx, ty = self.target
        painted = 0
        for i in range(self.STEPS):
            a = 2.0 * math.pi * i / self.STEPS
            x = int(round(tx + self.r * math.cos(a)))
            y = int(round(ty + self.r * math.sin(a)))
            if w.get(x, y) == "air":
                w.set(x, y, "fire")
                painted += 1
        self._eat(w)
        self.done += 1
        self.r -= self.SHRINK

        if self.r <= 1.2:
            self.burst(w)
        return painted

    def burst(self, w):
        """收上来了：炸开。半径 3.5 的火，尽量填满空气。"""
        tx, ty = self.target
        for dy in range(-3, 4):
            for dx in range(-3, 4):
                if dx * dx + dy * dy > 12:
                    continue
                if w.get(int(tx) + dx, int(ty) + dy) == "air":
                    w.set(int(tx) + dx, int(ty) + dy, "fire")
        self.dead = True
        self.reason = "收讫"


# ---------------------------------------------------------------------------
# 小工具
# ---------------------------------------------------------------------------

def _ring(r):
    """半径 r 的方环（只要边，不要内部）—— 从近到远搜东西用。"""
    if r <= 0:
        yield (0, 0)
        return
    for d in range(-r, r + 1):
        yield (d, -r)
        yield (d, r)
    for d in range(-r + 1, r):
        yield (-r, d)
        yield (r, d)


def _outward(end, cells):
    """端点朝外的方向：从它唯一那个邻居，指向它自己。"""
    x, y = end
    for dx, dy in _NB4:
        if (x + dx, y + dy) in cells:
            return (-dx, -dy)
    return None


def line4(a, b):
    """两格之间的 **4 连通** 补线（对角时多补一个拐角格）。

    普通 Bresenham 走对角时两格只有角相接 —— 而本模块的连通判据是 4 连通，
    于是「斜着画的一段」等于一段**断开的**线。补拐角之后，
    横一步、竖一步，虽然笔画看起来胖了一格，但它是连续的。
    """
    (x0, y0), (x1, y1) = a, b
    dx, dy = abs(x1 - x0), abs(y1 - y0)
    sx = 1 if x1 > x0 else -1
    sy = 1 if y1 > y0 else -1
    err = dx - dy
    out = [(x0, y0)]
    cx, cy = x0, y0
    guard = 0
    while (cx != x1 or cy != y1) and guard < 8192:
        guard += 1
        e2 = err * 2
        nx, ny = cx, cy
        if e2 > -dy:
            err -= dy
            nx += sx
        if e2 < dx:
            err += dx
            ny += sy
        if nx != cx and ny != cy:
            out.append((nx, cy))
        out.append((nx, ny))
        cx, cy = nx, ny
    return out


def bridge(f):
    """「差一口气」的两个端点之间该补哪几格（不含端点本身）。

    返回空列表 = 不需要补（或者根本不闭合）。
    """
    if f["gap"] is None or f["gap"] > CLOSE_GAP or f["gap"] == 0:
        return []
    a, b = f["ends"]
    path = line4(a, b)
    return [p for p in path if p != a and p != b]


def center_of(cells):
    xs = [p[0] for p in cells]
    ys = [p[1] for p in cells]
    return (sum(xs) / float(len(xs)), sum(ys) / float(len(ys)))


def perimeter_order(cells):
    """沿着形状走一圈的格子顺序 —— 追光要贴着笔画跑，不能按坐标排序乱跳。

    做法就是「顺着邻居一直走」：从最小的一格出发，每步走到一个没来过的邻居。
    一条环会整条走完；带岔的形状只走其中一支（追光本来也只是个装饰）。
    """
    if not cells:
        return []
    start = min(cells)
    order = [start]
    seen = {start}
    cur = start
    while True:
        nxt = None
        for nb in _NB4:
            p = (cur[0] + nb[0], cur[1] + nb[1])
            if p in cells and p not in seen:
                nxt = p
                break
        if nxt is None:
            break
        order.append(nxt)
        seen.add(nxt)
        cur = nxt
    return order


# ---------------------------------------------------------------------------
# 离线自测（不依赖游戏，直接 python scripts/arrayworks.py）
# ---------------------------------------------------------------------------

def _selftest():
    """用假的世界跑一遍：画环 / 画叉 / 画线 / 画一坨，看分型对不对。"""
    ok = [0, 0]

    def check(name, cond):
        ok[0 if cond else 1] += 1
        print(("  ok   " if cond else "  FAIL ") + name)

    # 12×12 的环
    ring = set()
    for x in range(3, 15):
        ring.add((x, 3))
        ring.add((x, 12))
    for y in range(3, 13):
        ring.add((3, y))
        ring.add((14, y))
    f = features(ring)
    check("环：无端点", not f["ends"])
    check("环：环数 1", f["cycles"] == 1)
    check("环：分型 ring", classify(f) == "ring")

    # 十字：一个交点 + 四个端点
    cross = set([(10, y) for y in range(4, 13)] + [(x, 8) for x in range(6, 15)])
    f = features(cross)
    check("十字：4 端点", len(f["ends"]) == 4)
    check("十字：无环", f["cycles"] == 0)
    check("十字：分型 ward", classify(f) == "ward")

    # 一条线
    line = set((x, 5) for x in range(4, 20))
    f = features(line)
    check("线：2 端点", len(f["ends"]) == 2)
    check("线：分型 line", classify(f) == "line")

    # 一坨实心（宽笔画的后果）
    blob = set((x, y) for x in range(4, 12) for y in range(4, 12))
    f = features(blob)
    check("实心块：内部格多", f["interior"] > 0.5)
    check("实心块：分型 junk", classify(f) == "junk")

    # 对角相接不算连通
    diag = set([(0, 0), (1, 1), (2, 2)])
    check("对角：切成 3 块", len(flood(diag)) == 3)

    # 一个能跑的最小世界
    name = {"cinnabar": "cinnabar"}
    w = FakeWorld({(x, y): "cinnabar" for (x, y) in ring})
    arr = Array("ring", ring, {(x, y): "cinnabar" for (x, y) in ring}, center_of(ring))
    w.set(8, 6, "steam")
    arr.age = 5          # 让这一次 tick 正好落在激活节拍上
    got = arr.tick(w, name)
    check("环阵：凝了一格水", got == 1 and w.get(8, 6) == "water")
    check("环阵：吃掉一格墨",
          sum(1 for v in w.cells.values() if v == "ash") == 1)

    # 被火烧到 → 反噬
    w2 = FakeWorld({(x, y): "cinnabar" for (x, y) in ring})
    a2 = Array("ring", ring, {(x, y): "cinnabar" for (x, y) in ring}, center_of(ring))
    w2.set(3, 3, "fire")
    a2.age = 29
    a2.tick(w2, name)
    check("被火碰 → 反噬", a2.dead and a2.reason == "反噬")

    # 被画笔擦掉 → 不炸，且剩下的墨还在（可以补阵）
    w3 = FakeWorld({(x, y): "cinnabar" for (x, y) in ring})
    a3 = Array("ring", ring, {(x, y): "cinnabar" for (x, y) in ring}, center_of(ring))
    w3.set(3, 3, "air")
    a3.age = 29
    a3.tick(w3, name)
    check("被擦掉 → 不炸", (not a3.dead) or a3.reason != "反噬")
    # 注意要把追光那一格算进来：它此刻是 spark，不是 cinnabar。
    left = sum(1 for v in w3.cells.values() if v != "ash")
    check("被擦掉 → 墨留在原地", left == len(ring) - 1)

    print("\n通过 %d，失败 %d" % (ok[0], ok[1]))
    return 0 if ok[1] == 0 else 1


class FakeWorld(object):
    """离线测试用的最小世界：一个 dict + 几个和内核同名的方法。"""

    def __init__(self, cells=None):
        self.cells = dict(cells or {})

    def get(self, x, y):
        return self.cells.get((x, y), "air")

    def get_id(self, x, y):
        # 离线测试里「id」直接用元素名：`verify` 只要求
        # `get_id` 的返回值和 `ids` 的**值**可比，名字刚好满足。
        return self.get(x, y)

    def set(self, x, y, name):
        if name == "air":
            self.cells.pop((x, y), None)
        else:
            self.cells[(x, y)] = name

    def name_of(self, mid):
        return mid

    def state(self, name):
        return {"steam": "gas", "smoke": "gas", "water": "liquid",
                "lava": "liquid", "oil": "liquid"}.get(name, "solid")


if __name__ == "__main__":
    raise SystemExit(_selftest())
