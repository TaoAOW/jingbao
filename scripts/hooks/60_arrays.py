# -*- coding: utf-8 -*-
"""阵列钩子 —— 把「画」接进世界
==============================

这个文件是 `arrayworks.py`（纯逻辑）和游戏之间的**唯一**接线处。
它做四件事，每件都很薄：

1. **记墨**：`on_paint` 时把阵材的格子记进 `_ink`，并在两帧之间补线
   （鼠标拖太快会留下缝，缝会让阵断成两截）。
2. **落阵**：按 `G`，把 `_ink` 里连成一片的格子交给 `arrayworks.flood`
   → 分型 → 变成一座活的阵。
3. **推进**：每 tick 让所有阵各跑一次，把反噬/散掉的收掉。
4. **报数**：往 HUD 底部写一行状态。**没有这一行，玩家不知道自己在干什么。**

为什么阵不是「元素行为」（`@behavior`）
---------------------------------------
`engine.py` 里写得很清楚：挂了 `@behavior` 的元素会让所在的 chunk
**永远保持活跃**（否则区块休眠后回调再也不触发）。一座阵有几十格，
如果每格都挂行为，等于让玩家画出几十个永不休眠的热点 ——
而 `on_tick` 每 tick 只跑**一次**，与格数无关。阵是「实体」，不是「元素」。
"""

from engine import (chance, log, on_key, on_paint, on_start, on_tick, on_ui,
                    play, reaction, select_material, set_brush, ui)

import arrayworks as aw
import logicdemo as ld
import logicworks as lw
import prefabs as pf

try:
    from time import time as _now
except Exception:      # noqa: BLE001
    def _now():
        return 0.0

# ---------------------------------------------------------------------------
# 加载期：阵材的环境反应
# ---------------------------------------------------------------------------
#
# 这两条让阵**长在世界里**，而不是浮在它上面：
#   * 酸会慢慢啃掉朱砂 —— 阵怕酸；
#   * 岩浆会把朱砂烧成岩浆 —— 阵怕火，而且烧穿之后反噬会连锁。
#
# 写成声明式反应（Rust 快路径），因为「一池岩浆泡着一座阵」每 tick 会
# 判定上千次，用 Python 回调会把帧率打穿。

reaction("acid", "cinnabar", into_a="acid", into_b="air", chance=0.02)
reaction("lava", "cinnabar", into_a="lava", into_b="lava", chance=0.12)

# ---------------------------------------------------------------------------
# 示范场面板
# ---------------------------------------------------------------------------
#
# 「逻辑门示范场」是**一键版预制件**：把 `logicdemo.py` 里那张离线验过的板子
# （时钟 / 与 / 异或 / 半加器）一次铺到主角头顶，然后走和平常完全一样的
# `_seal_chips` 通电流程。写进去的是真材料，一样会被火烧、被酸蚀、被挖断。
#
# 为什么放这个文件：铺完要记墨、切块、通电，而 `_ink` / `_seal_chips` 都在这里。

ui.panel(
    "demo",
    title="示范场",
    x=542, y=200, width=210,
    widgets=[
        ui.label("—— 电路 ——", uid="demo.title"),
        ui.button("铺逻辑门示范场", "demo.logic"),
        ui.label("时钟 / 与 / 异或 / 半加器", uid="demo.tip"),
    ],
)

# ---------------------------------------------------------------------------
# 状态（模块级；F5 热重载会清零，这是可以接受的 —— 阵本来就长在世界里）
# ---------------------------------------------------------------------------

#: (x, y) -> (元素名, 元素 id)
_ink = {}

#: 上一次落笔：[格坐标, 时间戳, 材料名]。用来在两帧之间补线。
#:
#: 时间戳和材料名是**必须**的，踩过两次：
#:   * 只记坐标 → 「画完一个圈、再点一下别处」时，会把上一笔的结尾和这一笔
#:     连成一条**横穿整个形状的直线**（实测在圆里补出一条 29 格的赤铜弦）；
#:   * 只记时间不记材料 → 换笔之后那一下也会跟前一笔连起来。
_last = [None, 0.0, None]

#: 两笔之间超过这么久（秒）就当成两次独立的笔画，不补线。
STROKE_GAP = 0.30

#: 活着（和刚死还没收）的阵
_arrays = []

#: 落成之后的电路（它们不消耗自己，见 logicworks.Chip）
_chips = []

#: 正在收账的咒
_curses = []

#: `B` 键循环的笔：材料名 + 给人看的名字
_TOOLS = [
    ("cinnabar", "朱砂·画阵"),
    ("wire", "银线·导线"),
    ("gate_and", "赤铜·与门"),
    ("gate_xor", "玄铁·异或门"),
    ("curse_ink", "黑墨·咒"),
]
_tool = [0]

#: 预制件下标。`None` = 当前是普通笔；否则左键点一下 = 盖一个预制件。
#:
#: 为什么要有它：规则要求「两条路等长、门格正好落在三岔口」，
#: 手画十分钟还九成会错，而且错了只表现成「它不亮」。形状交给代码，
#: 判定仍然交给拓扑 —— 预制件给的是笔，不是结果。
_prefab = [None]
_PREFAB_LAST = [0.0]

#: 两次盖预制件之间至少隔这么久（秒）。按住左键不会连盖一屋子。
PREFAB_COOLDOWN = 0.45

#: 这一局的累计读数
_stats = {"sealed": 0, "fizzled": 0, "purged": 0, "condensed": 0,
          "moved": 0, "backfired": 0, "deaths": 0}

#: 元素名 → id 缓存（热重载后重新填）
_ids = [None]

#: 世界里的石头数够不够铺完地形（够 = 可以放主角了）
_world_ready = [False]


def _id_map(w):
    if _ids[0] is None:
        _ids[0] = {n: w.id_of(n) for n in aw.INK}
    return _ids[0]


# ---------------------------------------------------------------------------
# 记墨
# ---------------------------------------------------------------------------

def _disc(x, y, r):
    """和内核 `paint_circle` 完全一致的圆盘（含边界格）。"""
    for dy in range(-r, r + 1):
        for dx in range(-r, r + 1):
            if dx * dx + dy * dy <= r * r:
                yield (x + dx, y + dy)


def _line(a, b):
    """补线用 `arrayworks.line4` —— 那里保证 4 连通。

    （本地曾经手写过一版普通 Bresenham，结果是「画得很圆的圈，
    落阵时碎成四段弧」：斜边上每两格只有角相接。教训写在 `line4` 的文档里。）
    """
    return aw.line4(a, b)


@on_paint
def track_ink(w, x, y, radius, mat):
    """笔刷落一次就记一次。只有阵材会被记进来。"""
    # ---- 盖预制件模式 ----
    if _prefab[0] is not None:
        now = _now()
        if now - _PREFAB_LAST[0] < PREFAB_COOLDOWN:
            return
        _PREFAB_LAST[0] = now
        # 引擎已经把这一笔的圆盘画下去了（普通材料），先擦掉，别留个疙瘩。
        for (cx, cy) in _disc(x, y, radius):
            w.set(cx, cy, "air")
        _place(w, x, y)
        return

    name = w.name_of(mat)
    # 记两种东西：**阵材**（朱砂/水银/盐/血墨）和**脉线材**（银/赤铜/玄铁/光点/余烬）。
    # 漏掉后者是最容易犯的错：画了银线但没被记，按 G 就「什么也没发生」。
    is_ink = (name in aw.INK or name in aw.CURSE or name in aw.INSULATOR
              or name in lw.LOGIC_NAMES)

    # --- 擦除 ---
    if mat == 0 or name == "air":
        for (cx, cy) in _disc(x, y, min(radius, 6)):
            _ink.pop((cx, cy), None)
        _last[0] = None
        return

    if not is_ink:
        _last[0] = None
        return
    # 粗笔不当阵笔：一坨实心块分型必然是废阵，跟踪它只是白花钱。
    if radius > 6:
        return

    mid = mat
    # 补线：细笔拖快了会断，断了阵就不连通。
    #
    # 条件是「位置变了」而不是「隔了 2 格以上」——曾经写成后者，
    # 结果**正好斜着走一格**的时候（鼠标在圆弧上最常见的步长）不补线，
    # 留下一处对角相接的缝，一个圆被切成四段弧。
    #
    # 还要判断「是不是同一笔」：上一笔的结尾不能和这一笔的开头连起来。
    now = _now()
    lpos, lt, lname = _last[0], _last[1], _last[2]
    fresh = (lpos is not None and lname == name
             and (now - lt) < STROKE_GAP and lpos != (x, y))
    if radius == 0 and fresh:
        for (cx, cy) in _line(lpos, (x, y)):
            if w.in_bounds(cx, cy):
                w.set(cx, cy, name)
                _ink[(cx, cy)] = (name, mid)

    for (cx, cy) in _disc(x, y, radius):
        if w.in_bounds(cx, cy):
            _ink[(cx, cy)] = (name, mid)
    _last[0] = (x, y)
    _last[1] = now
    _last[2] = name


# ---------------------------------------------------------------------------
# 落阵
# ---------------------------------------------------------------------------

def _place(w, cx, cy):
    """把当前预制件盖在点击处（居中），然后走**和平常完全一样**的落阵流程。"""
    p = _prefab[0]
    if p is None:
        return
    pw, ph = pf.size(p)
    x0 = cx - pw // 2
    y0 = cy - ph // 2
    laid = 0
    # **先把占位清成空气，再画。**
    #
    # 预制件是「施工」，不是「贴纸」：如果直接把线画进岩层里，
    # 像活塞、灯这种要往外伸一格的器件就会被石头堵死 ——
    # 而症状是「放下去之后它不动」，不会报错。
    for dy in range(ph):
        for dx in range(pw):
            if w.in_bounds(x0 + dx, y0 + dy):
                w.set(x0 + dx, y0 + dy, "air")
    for (x, y), name in pf.cells(p, x0, y0).items():
        if not w.in_bounds(x, y):
            continue
        w.set(x, y, name)
        # 只有「法术材料」才记进 `_ink` 等落阵。
        # 预制件里可以顺带摆一点布景（小机器里那颗沙），
        # 它们要是被记进去，就会被当成一块墨 → 分型失败 → 烧成灰。
        if (name in aw.INK or name in aw.CURSE or name in aw.INSULATOR
                or name in lw.LOGIC_NAMES):
            _ink[(x, y)] = (name, w.id_of(name))
        laid += 1
    log("[预制] PLACE %s %d 格 于 (%d,%d)" % (p["name"], laid, x0, y0))
    _seal(w)


def _purge_stale(w):
    """把已经被别的东西换掉的墨从表里删掉。"""
    for p, (n, i) in list(_ink.items()):
        if w.get_id(p[0], p[1]) != i:
            del _ink[p]


def _seal(w):
    """按 G：把当前墨迹切块。**阵材归阵，脉线材归芯片。**

    两族材料分开切块：一块画在地上，可能是法术（会烧自己），
    也可能是电路（只会换状态）。判据是**材料**，不是形状 ——
    同一个圈，用朱砂画是环阵，用银线画就是延迟线。
    """
    _purge_stale(w)
    if not _ink:
        w.hud("[阵] 还没有墨 —— 按 B 选笔，[ 把笔宽调到 1，然后画")
        return

    curse_cells = {p for p, v in _ink.items() if v[0] in aw.CURSE}
    ink_cells = {p for p, v in _ink.items()
                 if v[0] not in lw.LOGIC_NAMES and v[0] not in aw.CURSE}
    logic_cells = {p for p, v in _ink.items() if v[0] in lw.LOGIC_NAMES}

    made = _seal_arrays(w, ink_cells)
    chips = _seal_chips(w, logic_cells)
    curses = _seal_curses(w, curse_cells)

    if made:
        w.hud("[阵] 落成 %d 座 · 共 %d 座" % (made, len([a for a in _arrays if not a.dead])))
    elif chips:
        w.hud("[芯] 落成 %d 块 · 已通电" % chips)


def _sky_anchor(w):
    """示范场该放在哪：主角头顶的天空（没主角就放世界正中）。

    用「这一列第一格非天空材料」当地表，把板子架在地表上方 80 格 ——
    即使主角在地下，板子也会落在**头顶的天空**里，而不是被岩层埋掉。
    """
    x = w.width // 2
    pid = w.player_id()
    if pid:
        st = w.sprite_state(pid)
        if st is not None:
            x = int(st[0])
    sky = ("air", "cloud", "steam", "smoke", "fire")
    surface = w.height - 60
    for y in range(8, w.height):
        if w.get(x, y) not in sky:
            surface = y
            break
    return x - 15, max(6, surface - 80)


@on_ui
def demo_on_widget(w, uid, value):
    if uid == "demo.logic":
        _stamp_logic_demo(w)


def _stamp_logic_demo(w):
    """铺逻辑门示范场：写板子 → 记墨 → 切块 → 通电。"""
    ox, oy = _sky_anchor(w)
    placed = ld.stamp(w, ox, oy)
    if not placed:
        w.hud("[示范] 没有地方铺（世界太小？）")
        return
    for (x, y, name) in placed:
        _ink[(x, y)] = (name, w.id_of(name))
    _purge_stale(w)
    logic_cells = {p for p, v in _ink.items() if v[0] in lw.LOGIC_NAMES}
    made = _seal_chips(w, logic_cells)
    play("bling", volume=0.6, speed=1.5)
    w.hud("[示范] 铺 %d 格电路 · 通电 %d 块：时钟 / 与 / 异或 / 半加器（1+1=10）"
          % (len(placed), made))
    log("[示范] LOGIC DEMO %d 格 于 (%d,%d)，通电 %d 块" % (len(placed), ox, oy, made))


def _sprite_points(w):
    """世界里的活物坐标。咒要「认名」，就得先知道有谁。"""
    pts = []
    for name in ("slime", "hero"):
        for sid in w.sprite_ids(name):
            st = w.sprite_state(sid)
            if st is not None:
                pts.append((st[0], st[1]))
    return pts


def _seal_curses(w, curse_cells):
    """黑墨那一路：每连成一片就是一道咒。

    认名的参考点是**鼠标**（`w.cursor()`），不是阵自己的中心 ——
    这样「指哪儿咒哪儿」：你鼠标指着谁，咒就认谁，哪怕阵画在三格外。
    """
    if not curse_cells:
        return 0
    pts = _sprite_points(w)
    aim = w.cursor()
    made = 0
    for comp in aw.flood(curse_cells):
        if len(comp) < 8:
            continue
        mats = {p: _ink[p][0] for p in comp}
        for p in comp:
            _ink.pop(p, None)
        cur = aw.Curse(comp, mats, aw.center_of(comp))
        cur.lock(pts, aim)
        _curses.append(cur)
        made += 1
        tx, ty = cur.target
        log("[咒] CURSE %d 格 · 认准 (%d,%d) · 起手半径 %.1f"
            % (len(comp), int(tx), int(ty), cur.r))
        play("boom", volume=0.5, speed=0.55)
    return made


def _seal_chips(w, logic_cells):
    """把连成一片的脉线材变成芯片，并**通电**（点着第一个光点）。"""
    if not logic_cells:
        return 0
    made = 0
    for comp in aw.flood(logic_cells):
        if len(comp) < 3:
            # 1~2 格的「线」多半是手滑，不当电路。
            # 下限取 3 而不是 6：灯/活塞这种预制件本身就很小（4 格、3 格），
            # 门槛高了它们会被静默丢掉 —— 而「放下没反应」是最难查的一类失败。
            continue

        # 和阵一样要「补一口气」：手画出来的圈几乎不可能在像素上闭合，
        # 而**没闭合的环不是延迟线**，光点跑到头就灭了 —— 玩家会以为电路坏了。
        #
        # 但补线只该用在「本来想画个圈」的场合。灯/活塞这种 4 格小件，
        # 两个端点相距 3 格属于正常开路，补上去就是给电路打短路。
        # 所以加一条硬门槛：**短于 12 格的东西不补**。
        f = aw.features(comp)
        patch = aw.bridge(f) if len(comp) >= 12 else []
        if patch:
            for p in patch:
                w.set(p[0], p[1], "wire")
                _ink[p] = ("wire", _ink[next(iter(comp))][1])
                comp.add(p)
            log("[芯] 补线 %d 格（两端差 %d 格，按闭合算）" % (len(patch), f["gap"]))

        kinds = {}
        for p in comp:
            n = _ink[p][0]
            if n == "gate_and":
                kinds[p] = "and"
            elif n == "gate_xor":
                kinds[p] = "xor"
            elif n == "lamp":
                kinds[p] = "lamp"
            elif n == "piston":
                kinds[p] = "piston"

        # ---- 接到已有芯片上？ ----
        #
        # 这是「用预制件搭电路」的关键一步：时钟、导线、门都是一小块一小块放下的，
        # 只有贴着已有芯片的边**并进去**，玩家才拼得出一个电路。
        # 判据就是 4 邻接（对角相接不算 —— 和整座系统的连通判据保持一致）。
        owner = None
        for c in _chips:
            if c.dead:
                continue
            for p in comp:
                x, y = p
                if ((x + 1, y) in c.cells or (x - 1, y) in c.cells
                        or (x, y + 1) in c.cells or (x, y - 1) in c.cells):
                    owner = c
                    break
            if owner is not None:
                break
        if owner is not None:
            owner.add_cells(comp, kinds, w)
            for p in comp:
                _ink.pop(p, None)
            made += 1
            log("[芯] MERGE +%d 格 → 共 %d 格 · 光点 %d"
                % (len(comp), len(owner.cells), len(lw.heads(owner.state))))
            play("bling", volume=0.5, speed=1.9)
            continue

        # 覆盖：和旧芯片重叠的格交出去
        for c in _chips:
            if not c.dead and c.cells & comp:
                c.cells -= comp
                for p in comp:
                    c.state.pop(p, None)
                if not c.cells:
                    c.dead = True
                    c.reason = "覆盖"
        chip = lw.Chip(comp, kinds)
        chip.seed(w)
        _chips.append(chip)
        made += 1
        for p in comp:
            _ink.pop(p, None)
        n_and = sum(1 for v in kinds.values() if v == "and")
        n_xor = sum(1 for v in kinds.values() if v == "xor")
        log("[芯] CHIP %d 格 · 与门 %d · 异或 %d · 端口 %d · 已通电"
            % (len(comp), n_and, n_xor, len(lw.ports(comp))))
        play("bling", volume=0.6, speed=1.6)
    return made


def _seal_arrays(w, ink_cells):
    """阵材那一路：切块 → 补笔 → 分型 → 落成（或者烧成灰）。"""
    made = 0
    for comp in aw.flood(ink_cells):
        f = aw.features(comp)

        # 「差一口气」自动补笔：两端在 3 格以内就当它闭合了。
        # 补上去的是**真墨**（会在世界网格里写下去），不是免费的效果 ——
        # 所以自持阵的账还是平的，只是世界替手抖的玩家把最后一格补圆。
        patch = aw.bridge(f)
        if patch:
            mat = _ink[next(iter(comp))]
            for p in patch:
                w.set(p[0], p[1], mat[0])
                _ink[p] = mat
                comp.add(p)
            log("[阵] 补笔 %d 格（两端差 %d 格，按闭合算）" % (len(patch), f["gap"]))
            f = aw.features(comp)

        kind = aw.classify(f)
        mats = {p: _ink[p][0] for p in comp}

        if kind == "junk":
            # 废阵：当场烧成灰。**必须当场化灰** —— 这是玩家唯一能学到的
            # 「这样画不行」的反馈，留着一坨废墨只会让人困惑。
            for (cx, cy) in comp:
                w.set(cx, cy, "ash")
                _ink.pop((cx, cy), None)
            _stats["fizzled"] += 1
            if len(comp) >= aw.MIN_CELLS:
                play("sizzle", volume=0.55)
                log("[阵] FIZZLE %d 格：%s" % (len(comp), _why_junk(f)))
            continue

        # 重叠的旧阵作废（覆盖，不炸）
        for a in _arrays:
            if not a.dead and a.alive & comp:
                a.dead = True
                a.reason = "覆盖"

        arr = aw.Array(kind, comp, mats, aw.center_of(comp))
        _arrays.append(arr)
        made += 1
        mix = {}
        for n in mats.values():
            mix[n] = mix.get(n, 0) + 1
        log("[阵] SEALED %s · %d 格 · 载流 %.1f · 中心 (%d,%d) · 材料 %s · 图 n=%d 端=%d 环=%d 内=%.2f"
            % (aw.KIND_NAME[kind], len(comp), arr.load(),
               arr.center[0], arr.center[1], mix,
               f["n"], len(f["ends"]), f["cycles"], f["interior"]))
        play("bling", volume=0.7, speed=1.0 + 0.15 * len(_arrays))

    # 阵太多：最老的散掉
    while len([a for a in _arrays if not a.dead]) > aw.MAX_ARRAYS:
        oldest = next(a for a in _arrays if not a.dead)
        oldest.dead = True
        oldest.reason = "阵满"

    _stats["sealed"] += made
    return made


def _why_junk(f):
    """给玩家解释一句「为什么不行」。"""
    if f["n"] < aw.MIN_CELLS:
        return "太小了（至少 %d 格）" % aw.MIN_CELLS
    if f["interior"] > 0.45:
        return "太粗了（笔宽调到 1 再画）"
    if f["cycles"] == 0 and len(f["ends"]) > 2:
        return "岔太多（环阵要闭合成圈，岔阵要正好 3~4 个头）"
    if f["cycles"] == 0 and len(f["ends"]) < 2:
        return "有一个头没画通"
    return "形状不对"


# ---------------------------------------------------------------------------
# 每 tick
# ---------------------------------------------------------------------------

@on_tick
def arrays_tick(w, tick, dt):
    ids = _id_map(w)

    # ---- 世界铺好了没有 ----
    if not _world_ready[0]:
        if tick >= 150 and w.count("stone") > 20000:
            _world_ready[0] = True
            log("[阵] 地形就绪")

    # ---- 推进每一座阵 ----
    for a in _arrays:
        if a.dead:
            continue
        worked = a.tick(w, ids)
        if worked:
            if not a.reported:
                a.reported = True
                log("[阵] WORK %s 第一次生效（%d 格）" % (aw.KIND_NAME[a.kind], worked))
            if a.kind == "ring":
                _stats["condensed"] += worked
            elif a.kind == "ward":
                _stats["purged"] += worked
            else:
                _stats["moved"] += worked
        if a.dead:
            if a.reason == "反噬":
                _stats["backfired"] += 1
                play("boom", volume=0.75, speed=0.85)
                log("[阵] 反噬！(%s)" % a.kind)
            elif a.reason in ("墨尽", "形散"):
                log("[阵] %s 散（%s）" % (aw.KIND_NAME[a.kind], a.reason))
        elif a.age == 90 and a.done == 0:
            # 「落成了，但一直没活干」是一个**需要说出来**的状态。
            # 不说的话，玩家看到的就是「阵在那儿，但什么也没发生」，
            # 而原因可能是周围根本没有它要用的东西（环阵只认蒸汽/烟）。
            log("[阵] IDLE %s：90 tick 内没找到可作用的目标（环阵要蒸汽/烟，"
                "岔阵要火，线阵要两端有液体/气体）" % aw.KIND_NAME[a.kind])

    if any(a.dead for a in _arrays):
        _arrays[:] = [a for a in _arrays if not a.dead]

    # ---- 推进每一块芯片 ----
    #
    # 和阵不同：**每 tick 都推进**，因为它不花钱。
    # 内部自己按 `period` 分频（60/3 = 20 Hz），看起来是「点跑得很快」。
    pulses = 0
    for c in _chips:
        if c.dead:
            continue
        c.tick(w)
        if c.pushes and not getattr(c, "push_reported", False):
            c.push_reported = True
            log("[芯] PISTON 第一次推动（累计 %d 格）" % c.pushes)
        pulses += len(lw.heads(c.state))
        if tick % 60 == 0:
            c.verify(w)
        if c.dead:
            log("[芯] 芯片散（%s）" % c.reason)
    if any(c.dead for c in _chips):
        _chips[:] = [c for c in _chips if not c.dead]

    # ---- 推进每一道咒 ----
    if _curses:
        pts = _sprite_points(w)
        for c in _curses:
            if c.dead:
                continue
            n = c.tick(w, pts)
            if n and not c.reported:
                c.reported = True
                log("[咒] WORK 收束中（半径 %.1f）" % c.r)
            if c.dead:
                if c.reason == "收讫":
                    play("boom", volume=0.9, speed=0.7)
                    log("[咒] DONE 收讫")
                else:
                    log("[咒] 咒散（%s）" % c.reason)
        if any(c.dead for c in _curses):
            _curses[:] = [c for c in _curses if not c.dead]

    # ---- HUD（施法面板） ----
    alive = len(_arrays)
    ink_left = sum(a.n for a in _arrays)
    if tick % 10 == 0:
        secs = tick // 60
        # 第一行是**施法状态**：现在拿的是什么、要放在哪、按什么。
        # 摆这一行的理由：施法 UI 里最常被问的两个问题是「我现在拿的是什么」
        # 和「它会落在哪」——这两件事必须在按下鼠标之前就有答案。
        if _prefab[0] is not None:
            pw, ph = pf.size(_prefab[0])
            c = w.cursor()
            where = "(%d,%d)" % (int(c[0]), int(c[1])) if c else "(光标在窗口外)"
            cast = ("[施法] 预制·%s  %d×%d  → %s    ｜ 左键放   P 换   B 换笔   G 落阵"
                    % (_prefab[0]["label"], pw, ph, where))
        else:
            cast = ("[施法] 笔 %s（笔宽 1）  ｜ 左键画   G 落阵   B 换笔   P 预制件"
                    % _TOOLS[_tool[0]][1])
        # 第二行是**世界状态**：几个阵、几块芯片、几道咒、活了多久。
        # 详细的读数已经搬到左侧的「逻辑门·分支」常显面板（`hooks/70_spellbar.py`），
        # 这里只留一行，免得和那两栏打架。
        w.hud("%s\n[阵] %d · 墨 %d    [芯] %d · 点 %d    [咒] %d · 存活 %02d:%02d"
              % (cast, alive, ink_left, len(_chips), pulses, len(_curses),
                 secs // 60, secs % 60))


# ---------------------------------------------------------------------------
# 按键 / 开场
# ---------------------------------------------------------------------------

@on_key
def array_keys(w, key):
    if key == "KeyG":
        _seal(w)
    elif key == "KeyL":
        # 喷一口蒸汽 —— 演示 / 调试用。
        #
        # 为什么需要它：环阵·凝 只吃蒸汽和烟，而蒸汽在正常世界里几乎见不到
        # （要么烧水、要么烧木头）。没有一个随时能造蒸汽的按钮，
        # 「环阵到底有没有在干活」这件事就只能靠猜 —— 我为此猜了整整一轮。
        # 顺带它也是沙盒里该有的东西：能自己造条件，才谈得上试。
        sid = None
        ids = w.sprite_ids("hero")
        if ids:
            sid = ids[0]
        if sid is None:
            w.hud("[阵] 喷汽需要一个活着的作者")
            return
        st = w.sprite_state(sid)
        if st is None:
            return
        hx, hy = int(st[0]), int(st[1])
        for dy in range(-3, 1):
            for dx in range(-2, 3):
                if w.get(hx + dx, hy + dy) == "air":
                    w.set(hx + dx, hy + dy, "steam")
        play("sizzle", volume=0.5, speed=1.2)
        w.hud("[阵] 喷了一口蒸汽（演示用：环阵·凝 会把它凝成水）")
    elif key == "KeyB":
        # 「换笔」：朱砂 → 银线 → 赤铜 → 玄铁 → 朱砂。
        #
        # 为什么需要它：选元素一定会被 Tab/滚轮改掉，而**画错材料不会有任何报错**，
        # 只是「按 G 什么也没发生」。与其让玩家记住「先按 Tab 循环到第 28 个元素」，
        # 不如给一个固定按键，顺便把四种笔画串成一圈 —— 画阵和画电路用的是同一只手。
        _tool[0] = (_tool[0] + 1) % len(_TOOLS)
        name, label = _TOOLS[_tool[0]]
        set_brush(0)
        select_material(name)
        play("bling", volume=0.4, speed=1.0 + 0.12 * _tool[0])
        w.hud("[笔] %s · 笔宽 1   —— 左键画，G 落阵" % label)
    elif key == "KeyP":
        # 预制件轮换：普通笔 → 时钟 → 与门 → 异或门 → 半加器 → 环阵 → 岔阵 → 咒 → 普通笔
        order = [None] + pf.ALL
        cur = _prefab[0]
        i = order.index(cur) if cur in order else 0
        _prefab[0] = order[(i + 1) % len(order)]
        label = "普通笔（回到手画）" if _prefab[0] is None else _prefab[0]["label"]
        play("bling", volume=0.45, speed=1.7)
        w.hud("[预制] → %s   —— 左键点一下盖出来" % label)


@on_start
def array_start(w):
    """开局把笔调成「阵笔」：朱砂 + 1 格宽。

    不做这一步，玩家会拿默认的 6 格笔刷画出一坨实心块，
    然后得到一句「废阵」，而且不知道为什么 —— 第一印象就毁了。
    """
    _ids[0] = None
    _world_ready[0] = False
    _chips[:] = []
    _curses[:] = []
    _tool[0] = 0
    # 开局**不抢笔刷半径**：强制 0 会让玩家以为「笔刷缩小坏了」
    # （半径已经是最小，再按 [ 或点 UI 的 − 都不会有变化）。
    # 想要 1 格阵笔，按 B 换笔时会自动设 0。
    select_material("cinnabar")
    log("[阵] 开局：笔=朱砂 · 左键画阵 · G 落阵（按 B 换笔=1 格宽）")
