# -*- coding: utf-8 -*-
"""地形生成器 —— **把世界当成一份 ASCII 文本**。

这个模块只做三件事：**生成、读写、铺开**。
它和音效（`chiptune.py`）是同一套思路的第二个实例：

    一份文本  ──解析──▶  一维数组  ──一次 set_rect──▶  世界

（v0.2 起没有玩家：文中「出生点 / 出生台地」相关的坐标与校验保留给以后，
地图生成本身不受影响。）

和另外两个不同的是，这次生成的是**地形**，所以这份文本还有第二重身份：
**它就是世界种子。** 同一个种子必然长出同一张地图；想换世界就换种子，
想微调就打开 `scripts/maps/world.txt` 直接改字符 —— 改一个字母改一格地形。

---

为什么值得做成"文本"
====================

* **可复现**：种子 → 文本 → 地形，三步都是确定的。存档只要存那份文本。
* **可 diff**：换种子长出来的两张图，用 `git diff` 就能看出哪里变了。
* **可手改**：想让出生点旁边多一池水？找到那一行，把 `.` 改成 `w`。
* **可被 AI 读**：语言模型看不懂 90k 个 u16，但看得懂字符画（见下）。

---

给 AI 留的口子
==============

`describe()` 会把地图缩成一张 100×40 左右的字符画 + 几行统计，
小到能塞进 8B 模型的上下文里。所以模型可以"看见"这个世界，
并且能对它说点什么 —— 这是后面"AI 当世界编辑"的基础。

命令行
======

    python scripts/terraingen.py                  # 自检（不需要游戏）
    python scripts/terraingen.py new 12345        # 用种子 12345 生成一张新地图
    python scripts/terraingen.py new 12345 desert # 指定风格
    python scripts/terraingen.py show             # 把当前地图画在终端里
    python scripts/terraingen.py verify           # 检查当前地图是否可玩
"""

import os
import random
import sys

__all__ = [
    "CHAR_OF", "NAME_OF", "generate", "to_text", "from_text",
    "load", "save", "paint", "describe", "verify", "MAP_DIR", "DEFAULT_MAP",
]

MAP_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "maps")
DEFAULT_MAP = os.path.join(MAP_DIR, "world.txt")

# ---------------------------------------------------------------------------
# 字符表：一个字符 = 一种元素
# ---------------------------------------------------------------------------
#
# 选字符的标准是**在终端里一眼能分辨**，而且尽量像它代表的东西：
# '#' 是石头、's' 是沙、'w' 是水…… '.' 是空气（也是最好打的透明字符）。

CHAR_OF = {
    "air": ".",
    "stone": "#",
    "sand": "s",
    "water": "w",
    "lava": "l",
    "oil": "o",
    "acid": "a",
    "wood": "W",
    "plant": "p",
    "gunpowder": "g",
    "virus": "v",
    "snow": "*",
    "ice": "i",
    "moss": "m",
    "vine": "T",
    "mushroom": "u",
    "mud": "d",
    "crystal": "c",
    "glowstone": "G",
    "sandstone": "S",
    "ash": "x",
    "hellrock": "H",
    "copper": "C",
    "iron": "F",
    "gold": "Y",
    "cloud": "Q",
}
NAME_OF = dict((c, n) for n, c in CHAR_OF.items())

AIR = "."
STONE = "#"
SAND = "s"
WATER = "w"
LAVA = "l"
OIL = "o"
ACID = "a"
WOOD = "W"
PLANT = "p"
GUNPOWDER = "g"
SNOW = "*"
ICE = "i"
MOSS = "m"
VINE = "T"
MUSHROOM = "u"
MUD = "d"
CRYSTAL = "c"
GLOWSTONE = "G"
SANDSTONE = "S"
ASH = "x"
HELLROCK = "H"
COPPER = "C"
IRON = "F"
GOLD = "Y"
CLOUD = "Q"

#: 生物群系。顺序就是"温度梯度"的顺序，低频噪声按值切段选群系。
BIOMES = ["snow", "rocky", "forest", "plain", "desert"]

#: 风格 → (树种密度, 含沙量)。生物群系由噪声决定，style 只调这两个权重。
STYLES = {
    "mixed": (0.55, 0.5),
    "desert": (0.05, 1.0),
    "forest": (1.0, 0.15),
    "rocky": (0.25, 0.05),
}


# ---------------------------------------------------------------------------
# 噪声：纯 Python 的确定性 value noise + fBm
# ---------------------------------------------------------------------------
#
# 不引第三方库（scripts/ 是随游戏分发的）。也不用 numpy：
# 一维 400 个点、五个八度，纯 Python 只要几千次运算，比启动 numpy 还快。

def _value_noise(rng, n, cells):
    """在 [0,1] 上取 n 个平滑随机值，由 cells 个控制点插值得到。"""
    cells = max(1, cells)
    pts = [rng.random() for _ in range(cells + 1)]
    out = [0.0] * n
    span = max(1, n - 1)
    for i in range(n):
        t = i * cells / span
        j = int(t)
        if j >= cells:
            j = cells - 1
        f = t - j
        f = f * f * (3.0 - 2.0 * f)          # smoothstep：比线性插值自然得多
        out[i] = pts[j] * (1.0 - f) + pts[j + 1] * f
    return out


def _fbm(rng, n, octaves, cells0):
    """分形叠加噪声。低频决定大形状，高频决定细节。"""
    total = [0.0] * n
    amp = 1.0
    norm = 0.0
    cells = cells0
    for _ in range(octaves):
        v = _value_noise(rng, n, cells)
        for i in range(n):
            total[i] += v[i] * amp
        norm += amp
        amp *= 0.5
        cells *= 2
    return [t / norm for t in total]


def _caves(rng, cw, ch, fill=0.46, iters=4, keep=5):
    """元胞自动机挖洞。

    **在 1/4 分辨率上跑，再放大回去** —— 这是个关键取舍：
    全分辨率 400×225×4 轮 × 9 邻居 = 300 多万次 Python 循环，要好几秒；
    1/4 分辨率只要 20 万次，而且长出来的洞穴**更大更连贯**，反而更好看。

    `keep` 是"周围有多少格是墙才继续当墙"，调大洞就少。
    """
    grid = [[1 if rng.random() < fill else 0 for _ in range(cw)] for _ in range(ch)]
    for _ in range(iters):
        new = [[0] * cw for _ in range(ch)]
        for y in range(ch):
            row = grid[y]
            up = grid[y - 1] if y > 0 else None
            dn = grid[y + 1] if y < ch - 1 else None
            for x in range(cw):
                walls = 0
                for g in (up, row, dn):
                    if g is None:
                        walls += 3
                        continue
                    if x == 0:
                        walls += 1
                    else:
                        walls += g[x - 1]
                    walls += g[x]
                    if x == cw - 1:
                        walls += 1
                    else:
                        walls += g[x + 1]
                new[y][x] = 1 if walls >= keep else 0
        grid = new
    return grid


def _hash2(x, y, salt=0):
    """确定性 2D 哈希：同一个 (x, y) 永远得到同一个结果。

    和 `random.Random` 的区别：它**不消耗** rng 序列，所以可以随处调用
    （填充循环里每格一次都没关系），也不会影响后面 rng 步骤的可复现性。
    """
    h = ((x * 0x9E3779B1) ^ (y * 0x85EBCA77) ^ (salt * 0x27D4EB2F)) & 0xFFFFFFFF
    h ^= h >> 15
    h = (h * 0x2545F491) & 0xFFFFFFFF
    h ^= h >> 13
    return h


def _block(x, y, cell, salt=0):
    """按 `cell`×`cell` 的块取 0..99 的确定性值。

    和 `_hash2` 的唯一区别：**同一块里所有格子拿到同一个值**。

    为什么要它：逐格随机的 14% 岩浆、10% 水晶、5% 苔藓，放大到屏幕上
    就是一层「电视雪花」—— 每一格都独立发亮，眼睛读不出任何形状。
    按 2~5 格的块撒点，得到的是一块一块的色斑，才有像素画里那种质感。
    """
    return _hash2(x // cell, y // cell, salt) % 100


# ---------------------------------------------------------------------------
# 生成
# ---------------------------------------------------------------------------

def generate(width, height, seed=0, style="mixed"):
    """生成一张地图，返回**字符行的列表**（每行 width 个字符）。

    确定性：同一个 (seed, width, height, style) 永远得到完全相同的结果。
    这也是"种子"这个词在这里的全部含义。

    地形结构（从上到下）：

    * **天空** —— 空气 + 泰拉式的**浮空岛**（云石 + 石核 + 草皮，偶尔水池/水晶）；
    * **海洋** —— 世界**两侧**各一片海：地表在边缘逐渐沉入海面以下，海底铺沙；
    * **地表** —— 起伏的线，按生物群系铺雪 / 沙 / 草 / 岩石，正中是出生台地；
    * **地壳** —— 地表以下 12 格保证实心（否则地面像筛子）；
    * **洞穴带** —— 元胞自动机挖洞，**成片**发育，且**地下环境随地表生物群系**：
        snow→冰窟  desert→砂岩洞  forest→繁茂洞穴  plain→水晶洞  rocky→灰岩脉；
    * **矿层** —— 铜（浅）/ 铁（中）/ 金（深）/ 火药 / 油 / 酸 / 水晶 / 辉光石；
    * **地狱** —— 最底层：地狱岩 + 灰烬 + 岩浆池 + 辉光石脉。
    """
    tree_rate, sandiness = STYLES.get(style, STYLES["mixed"])
    rng = random.Random(seed)

    # ---- 1. 地表高度：五个八度的一维噪声 ----
    base = height * 0.30
    amp = height * 0.10
    hs = _fbm(rng, width, 5, 4)
    heights = [int(base + (v - 0.5) * 2.0 * amp) for v in hs]
    for x in range(width):
        if heights[x] < 10:
            heights[x] = 10
        if heights[x] > height - 40:
            heights[x] = height - 40

    # ---- 2. 海平面 + 两侧海洋 ----
    sea = int(base + amp * 0.5)
    hell_h0 = max(8, height // 9)
    ocean_w = max(24, width // 10)
    ocean_cap = max(2, (height - hell_h0) - sea - 4)   # 海底不能压进地狱层
    for x in range(width):
        t = min(x, width - 1 - x) / float(ocean_w)     # 0 = 岸边，1 = 海洋最深处
        if t < 1.0:
            d = min(int(6 + 30.0 * (1.0 - t) * (1.0 - t)), ocean_cap)
            heights[x] = max(heights[x], sea + d)       # 地表**沉到**海面以下

    # ---- 3. 出生台地：把世界正中一小段地表削平 ----
    # 必须高于海平面，否则出生点落在水下（自检会红）。
    spawn_x = width // 2
    # 台地跟着地形走；只有当地形本身沉到海面以下时，才把它抬到 sea-6
    # 的高度，否则海洋会把出生点淹掉（自检会红）。
    flat_y = min(heights[spawn_x], sea - 6)
    if flat_y >= sea:
        flat_y = sea - 6
    for x in range(spawn_x - 9, spawn_x + 10):
        if 0 <= x < width:
            heights[x] = flat_y

    # ---- 4. 生物群系 + 地下主题 ----
    bs = _fbm(rng, width, 2, 3)
    biomes = []
    for x in range(width):
        i = int(bs[x] * len(BIOMES))
        biomes.append(BIOMES[max(0, min(len(BIOMES) - 1, i))])

    #: 地表群系 → 地下环境（洞穴内饰与岩层替换都按它走）
    THEME_OF = {"snow": "ice", "desert": "sandstone",
                "forest": "lush", "plain": "crystal", "rocky": "ember"}
    themes = [THEME_OF[b] for b in biomes]

    # ---- 5. 洞穴：普通洞 + 繁茂洞（两个元胞自动机）----
    cw = max(8, width // 4)
    ch = max(8, height // 4)
    caves = _caves(rng, cw, ch, fill=CAVE_FILL, iters=CAVE_ITERS, keep=CAVE_KEEP)
    band = _fbm(rng, width, 2, 5)
    # 繁茂洞：更大的空腔，只在 forest / plain 主题下发育
    lush = _caves(rng, cw, ch, fill=0.55, iters=3, keep=5)
    lush_band = _fbm(rng, width, 2, 4)

    crust = 38                      # 地表以下这么多格保证实心（泰拉式：草皮下先厚厚一层土石，洞在更深处才密）
    hell_h = max(8, height // 9)    # 地狱层厚度
    hell_top = height - hell_h
    hell_roof = _fbm(rng, width, 2, 3)

    # ---- 6. 基础填充 ----
    rows = []
    for y in range(height):
        cy = y * ch // height
        crow = caves[cy]
        lrow = lush[cy]
        row = []
        for x in range(width):
            h = heights[x]
            if y < h:
                # 地面以上：海平面以下的行是水（两侧海洋 / 内陆湖泊共用这条）
                row.append(WATER if y >= sea else AIR)
                continue
            if y >= hell_top:
                roof = hell_top + int(hell_roof[x] * hell_h * 0.5)
                if y < roof:
                    row.append(STONE)             # 地狱顶盖
                    continue
                # 地狱：岩浆 / 灰烬都按**块**分布，不再是逐格撒点。
                # 逐格 14% 岩浆的结果是一锅芝麻糊；按 5×5 块之后才有「池」和「滩」。
                deep = y > hell_top + int(hell_h * 0.30)
                lake = _block(x, y, 5, 7)
                patch = _block(x, y, 3, 9)
                if deep and lake < 38:
                    row.append(LAVA)              # 岩浆池
                elif patch < 16:
                    row.append(ASH)               # 灰烬滩
                elif patch > 97:
                    row.append(GLOWSTONE)         # 辉光石（稀疏）
                else:
                    row.append(HELLROCK)
                continue
            cx = x * cw // width
            # 注意：_caves 返回的网格里 1 = 墙、0 = 洞，所以这里取反
            if (CAVES and not crow[cx] and band[x] > CAVE_BAND
                    and y > h + crust and y < hell_top - 4):
                row.append(AIR)
                continue
            if (themes[x] in ("lush", "crystal") and not lrow[cx]
                    and lush_band[x] > (0.40 if themes[x] == "lush" else 0.62)
                    and y > h + crust and y < hell_top - 4):
                row.append(AIR)
                continue
            depth = y - h
            b = biomes[x]
            if h > sea and depth <= 6:
                row.append(SAND)                  # 海底铺沙
            elif depth <= 2:
                if b == "snow":      row.append(SNOW)
                elif b == "desert":  row.append(SAND)
                elif b == "forest":  row.append(PLANT)
                elif b == "plain":   row.append(SAND if _block(x, y, 3, 31) < sandiness * 100 else PLANT)
                else:                row.append(STONE)
            elif depth <= 5:
                if b == "snow":      row.append(ICE if depth <= 4 else STONE)
                elif b == "desert":  row.append(SAND)
                elif b == "forest":  row.append(MUD if _block(x, y, 2, 11) < 70
                                                else (SAND if _block(x, y, 2, 12) < 40 else STONE))
                elif b == "plain":   row.append(MUD if _block(x, y, 2, 31) < 50 else
                                                (SAND if _block(x, y, 2, 33) < sandiness * 50 else STONE))
                else:                row.append(SAND if _block(x, y, 2, 32) < sandiness * 40 else STONE)
            elif depth <= 18:
                # **土层带**：地表草皮下面一层 12 格左右的土 / 沙 / 冰。
                # 这是「泰拉感」的一半：一眼能看出草皮下是土、土下才是石头，
                # 而不是像原来那样第 6 格就直接变成灰石头。
                if b == "snow":
                    row.append(ICE if _block(x, y, 3, 41) < 62 else STONE)
                elif b == "desert":
                    row.append(SAND if depth <= 9 else SANDSTONE)
                elif b == "forest":
                    row.append(MUD if _block(x, y, 3, 42) < 82 else STONE)
                elif b == "plain":
                    row.append(MUD if _block(x, y, 3, 43) < 62 else STONE)
                else:
                    row.append(STONE if _block(x, y, 3, 44) < 55 else SAND)
            else:
                t = themes[x]
                if t == "ice" and 6 <= depth <= 22:
                    row.append(ICE if _block(x, y, 2, 13) < 38 else STONE)
                elif t == "sandstone" and depth <= 26:
                    row.append(SANDSTONE if _block(x, y, 2, 13) < 50 else STONE)
                elif t == "ember" and y > hell_top - 30 and _block(x, y, 2, 13) < 16:
                    row.append(HELLROCK if _block(x, y, 2, 14) < 50 else ASH)
                elif t == "lush" and _block(x, y, 3, 13) < 5:
                    row.append(MUD)
                else:
                    # 水晶不再逐格撒在岩体里（那正是满屏青色噪点的来源），
                    # 改成后面「晶洞」那一步：只在洞穴壁上成簇出现。
                    row.append(STONE)
        rows.append(row)

    # ---- 6.5 隧道网：泰拉式的地下走廊 ----
    #
    # 元胞自动机只会长「团块」，长不出「走廊」—— 而泰拉地形最耐看的部分
    # 恰恰是那些横着爬、偶尔拐弯、接进大洞的细隧道。
    # 这里用随机游走在洞与洞之间补一张网：
    #   * 起点随机落在地下带（地表壳以下、地狱顶以上）；
    #   * 主方向水平，偶尔上下拐；半径 1~2 格，走一段偶尔挖一个「小厅」。
    # 约束只有两条：**不挖穿地表壳**（不然地面会像筛子），**不挖进地狱顶**。
    tunnel_count = max(24, width // 34)          # 3200 宽 → 94 条
    for _ in range(tunnel_count):
        tx = rng.randrange(16, max(17, width - 16))
        lo_y = max(16, int(heights[tx]) + crust + 4)
        hi_y = max(lo_y + 1, hell_top - 14)
        ty = rng.randrange(lo_y, hi_y)
        d = rng.choice((-1, 1))
        r = rng.choice((1, 1, 2))
        for _step in range(rng.randint(40, 170)):
            for dy in range(-r, r + 1):
                for dx in range(-r, r + 1):
                    if dx * dx + dy * dy > r * r:
                        continue
                    xx, yy = tx + dx, ty + dy
                    if not (2 <= xx < width - 2 and 2 <= yy < height - 2):
                        continue
                    if yy <= heights[xx] + crust:
                        continue
                    if yy >= hell_top - 4:
                        continue
                    rows[yy][xx] = AIR
            if rng.random() < 0.20:
                ty += rng.choice((-1, 1))
            tx += d
            if rng.random() < 0.02:
                d = -d
            if tx < 16 or tx > width - 16:
                break
            tx = max(16, min(width - 17, tx))
            ty = max(int(heights[tx]) + crust + 2, min(hell_top - 8, ty))
        # 收尾时三成概率挖一个「小厅」，让隧道不是一根等粗的管子
        if rng.random() < 0.35:
            rr = rng.randint(2, 4)
            for dy in range(-rr, rr + 1):
                for dx in range(-rr * 2, rr * 2 + 1):
                    if (dx * dx) / float((rr * 2) ** 2) + (dy * dy) / float(rr * rr) > 1.0:
                        continue
                    xx, yy = tx + dx, ty + dy
                    if not (2 <= xx < width - 2 and 2 <= yy < height - 2):
                        continue
                    if yy <= heights[xx] + crust or yy >= hell_top - 4:
                        continue
                    rows[yy][xx] = AIR

    # ---- 7. 洞穴内饰：苔藓地面 / 藤蔓 / 蘑菇 / 水池 / 水晶簇 ----
    for y in range(1, height - 1):
        row = rows[y]
        up = rows[y - 1]
        dn = rows[y + 1]
        for x in range(1, width - 1):
            if row[x] != AIR:
                continue
            if y <= heights[x] + crust:     # 别把天空/地表当洞穴
                continue
            t = themes[x]
            hh = _hash2(x, y, 17)
            if t == "lush":
                if dn[x] != AIR and _block(x, y, 2, 17) < 62:
                    row[x] = MOSS if _block(x, y, 3, 18) >= 10 else MUSHROOM
                elif up[x] != AIR and _block(x, y, 3, 23) < 10:
                    row[x] = VINE
                elif _block(x, y, 4, 24) < 3:
                    row[x] = WATER
            elif t == "ice":
                if dn[x] != AIR and _block(x, y, 2, 25) < 22:
                    row[x] = ICE
            elif t == "sandstone":
                if dn[x] != AIR and _block(x, y, 2, 26) < 18:
                    row[x] = SANDSTONE
            elif t == "ember" and y > hell_top - 20:
                if _block(x, y, 3, 27) < 2:
                    row[x] = ASH

    # ---- 7.5 晶洞：成簇长在洞壁上 ----
    #
    # 这是替代「6% 的水晶逐格撒满岩体」的那一步。做法：在洞穴带里随机找一格
    # **空气**，以它为中心往周围**石头**里长一个椭圆（半径 2~4），
    # 中心 3×3 换成辉光石当核、外圈换成水晶。
    #
    # 效果差别很大：原来是每块石头里都有零散的水晶点（读起来是噪点），
    # 现在是洞壁上偶尔一窝发光的水晶簇（读起来是「这里值得挖」）。
    y_lo_geode = int(base) + 16
    geodes = max(8, width // 240)
    for _ in range(geodes):
        for _attempt in range(40):
            gx = rng.randrange(8, width - 8)
            gy = rng.randrange(max(8, y_lo_geode), max(9, hell_top - 8))
            if rows[gy][gx] != AIR or gy <= heights[gx] + crust:
                continue
            r = rng.randint(2, 4)
            for dy in range(-r, r + 1):
                for dx in range(-r - 1, r + 2):
                    if (dx * dx) / float((r + 1) * (r + 1)) + (dy * dy) / float(r * r) > 1.0:
                        continue
                    x, y = gx + dx, gy + dy
                    if not (2 <= x < width - 2 and 2 <= y < height - 2):
                        continue
                    if rows[y][x] != STONE:
                        continue
                    core = abs(dx) <= 1 and abs(dy) <= 1
                    rows[y][x] = GLOWSTONE if core else CRYSTAL
            break

    # ---- 8. 矿囊：泰拉式的小块矿囊 ----
    #
    # 原来是「随机游走画一条细线」，放大后是一条虚线；泰拉的矿是一小窝一小窝的。
    # 现在改成椭圆矿囊（半径 1~2，偶尔 3），数量和大小按世界宽度缩放。
    def pocket(char, n, lo, hi, r_lo=1, r_hi=2):
        scale = max(1.0, width / 400.0)
        for _ in range(int(n * scale)):
            for _try in range(24):
                x = rng.randrange(4, width - 4)
                y = rng.randrange(lo, max(lo + 1, hi))
                if rows[y][x] != STONE:
                    continue
                r = rng.randint(r_lo, r_hi)
                for dy in range(-r, r + 1):
                    for dx in range(-r, r + 1):
                        if dx * dx + dy * dy > r * r:
                            continue
                        xx, yy = x + dx, y + dy
                        if 0 <= xx < width and 0 <= yy < height and rows[yy][xx] == STONE:
                            rows[yy][xx] = char
                break

    y_lo = int(base) + 8
    pocket(COPPER, 52, y_lo + 6, int(height * 0.45))
    pocket(IRON, 46, int(height * 0.32), int(height * 0.64))
    pocket(GOLD, 30, int(height * 0.50), hell_top - 8)
    pocket(GUNPOWDER, 22, y_lo + 10, int(height * 0.62), 1, 2)
    pocket(OIL, 26, int(height * 0.28), int(height * 0.62), 1, 2)
    pocket(ACID, 12, int(height * 0.40), int(height * 0.70), 1, 1)
    pocket(GLOWSTONE, 26, int(height * 0.55), hell_top - 6, 1, 2)
    # 水晶交给「晶洞」那一步（长在洞壁上），这里不再撒。

    # ---- 9. 浮空岛（泰拉式）----
    islands = max(3, width // 400)
    sky_top = max(7, min(sea - 6, (height * 2) // 5))
    rx_lo = max(6, width // 100)
    rx_hi = max(rx_lo + 4, width // 50)
    for _ in range(islands):
        # 避开出生台地两侧各 30 格；小地图上两侧带太窄时退回全范围
        band_l = list(range(24, spawn_x - 29))
        band_r = list(range(spawn_x + 29, width - 23))
        pool = band_l + band_r
        if len(pool) < 2:
            pool = list(range(24, max(25, width - 24)))
        ix = rng.choice(pool)
        iy = rng.randrange(6, sky_top)
        rx = rng.randint(rx_lo, rx_hi)
        ry = rng.randint(3, 6)
        for dy in range(-ry, ry + 1):              # 云体（椭圆，只画在空气上）
            for dx in range(-rx, rx + 1):
                if (dx * dx) / float(rx * rx) + (dy * dy) / float(ry * ry) <= 1.0:
                    x, y = ix + dx, iy + dy
                    if 2 <= x < width - 2 and 0 <= y < height and rows[y][x] == AIR:
                        rows[y][x] = CLOUD
        for dy in range(-ry, ry // 2 + 1):         # 上半是石核，底下留云边
            for dx in range(-rx, rx + 1):
                x, y = ix + dx, iy + dy
                if 2 <= x < width - 2 and 0 <= y < height - 2 and rows[y][x] == CLOUD:
                    rows[y][x] = STONE
        top = iy - ry                              # 顶层草皮
        for dx in range(-rx, rx + 1):
            x = ix + dx
            if 2 <= x < width - 2 and 0 <= top < height and rows[top][x] == STONE:
                rows[top][x] = {"snow": SNOW, "desert": SAND,
                                "forest": MOSS, "plain": PLANT}.get(biomes[x], STONE)
        if _hash2(ix, iy, 23) % 100 < 45:          # 岛心小水池
            for dy in range(0, 3):
                for dx in range(-2, 3):
                    x, y = ix + dx, top + 1 + dy
                    if 2 <= x < width - 2 and 0 <= y < height and rows[y][x] == STONE:
                        rows[y][x] = WATER
        if _hash2(ix, iy, 29) % 100 < 40:          # 偶有水晶
            if 2 <= ix < width - 2 and 0 <= top < height \
                    and rows[top][ix] in (STONE, MOSS, PLANT, SNOW, SAND):
                rows[top][ix] = CRYSTAL

    # ---- 10. 树：森林最密，平原零星，雪原少量针叶 ----
    x = 6
    while x < width - 6:
        x += rng.randint(7, 16)
        if x >= width - 6:
            break
        if abs(x - spawn_x) < 14:        # 出生台地周围留空，别挡住视线
            continue
        b = biomes[x]
        rate = {"forest": 1.0, "plain": 0.35, "snow": 0.25}.get(b, 0.0) * tree_rate
        if rate <= 0 or rng.random() > rate:
            continue
        h = heights[x]
        if h <= sea + 1:
            continue
        trunk = rng.randint(4, 8)
        for k in range(1, trunk + 1):
            ty = h - k
            if ty >= 0:
                rows[ty][x] = WOOD
        top = h - trunk
        leaf = SNOW if b == "snow" else PLANT
        for dy in range(-3, 1):
            for dx in range(-2, 3):
                ty, tx = top + dy, x + dx
                if 0 <= ty < height and 0 <= tx < width and abs(dx) + abs(dy) <= 3:
                    if rows[ty][tx] == AIR:
                        rows[ty][tx] = leaf

    # ---- 11. 边界：两格实心，东西掉不出去 ----
    for y in range(height):
        for x in list(range(2)) + list(range(width - 2, width)):
            rows[y][x] = STONE
    for y in list(range(2)) + list(range(height - 2, height)):
        for x in range(width):
            rows[y][x] = STONE

    # ---- 12. 出生点上方保证通畅（清掉可能挡路的树冠）----
    for dy in range(-8, 1):
        ty = flat_y + dy
        if 2 <= ty < height - 2:
            for dx in range(spawn_x - 4, spawn_x + 5):
                if 2 <= dx < width - 2:
                    rows[ty][dx] = AIR

    return ["".join(r) for r in rows]

#: 边界厚度（格）。地图四周都是实心石头，防止东西掉出去。
BORDER = 2

#: 出生点离地多高（格）。
#:
#: **这个数不能小。** 出生点坐标是「立脚点」左上角，而立脚的身体有十几格高 ——
#: 只让出生点离地 3 格的话，一大半会埋进地里。
#: 干脆让它从空中落下来，顺便也像那么回事。
#:
#: （v0.2 起没有玩家：这个坐标暂时没有消费者，保留给以后。）
SPAWN_CLEARANCE = 22

# ---------------------------------------------------------------------------
# 洞穴：普通洞（下面四个旋钮）+ 繁茂洞（参数在 generate 里）
# ---------------------------------------------------------------------------
#
#   CAVE_BAND  只有低频噪声高于它的地段才发育洞穴 → 洞穴是**成片**的，
#              而不是全图均匀撒胡椒面。调高 = 洞更少。
#   CAVE_FILL  元胞自动机的初始随机密度。调低 = 洞更少。
#   CAVE_ITERS 平滑轮数。轮数越多洞越圆润、也越容易连成一片。
#   CAVE_KEEP  周围墙数 ≥ 它才继续当墙。调高 = 洞更少。
CAVES = True
CAVE_BAND = 0.55
CAVE_FILL = 0.60
CAVE_ITERS = 3
CAVE_KEEP = 5


def spawn_point(rows=None):
    """世界出生台地上方的坐标，返回 ``(x, y)``。

    给「出生点」用（v0.2 起没有玩家，先留着）—— 出生点**必须在地表**，
    不能生在矿洞里。
    这是从地图里**算**出来的，不是写死的常量：改了种子、换了地图尺寸，
    出生点自动跟着走。

    ⚠️ 三个都是实测踩出来的坑：

    1. 扫描要从 `BORDER` 行之后开始。第 0 行是**边界石头**，
       从 0 开始扫会把边界当地表，出生点直接落在世界顶上的墙里。
    2. 返回的高度要比地面高 `SPAWN_CLEARANCE` 格。给的坐标是
       「立脚点」左上角，贴着地面生会埋进地里。
    3. **水面不是地面。** 只判「非空气」的话，世界正中那列如果是一片湖，
       就会把水面当地表 —— 出生点落在湖中央。所以这里只认**固体 / 粉末**，
       并且从中心列向两侧找，直到找到一块真正的岸。
    """
    if rows is None:
        rows, _ = load()
    if not rows:
        return (100, 40)
    h = len(rows)
    w = max(len(r) for r in rows)
    cx = w // 2

    # 液体不能站。油和酸也一样 —— 站上去就是持续掉血。
    liquid = (WATER, LAVA, OIL, ACID)

    def surface(x):
        """这一列的**地表**行号；如果这列是水面，返回 None。

        关键在于「第一个非空气格」必须是实心。只跳过液体去找下面的固体
        是不够的 —— 那样会找到**湖底**，出生点落在水下。
        """
        for y in range(BORDER, h):
            if y >= len(rows) or x >= len(rows[y]):
                continue
            c = rows[y][x]
            if c == AIR:
                continue
            # 第一个非空气格是液体 → 这条列是湖 / 岩浆 / 酸，不能站
            if c in liquid:
                return None
            # 木头和植物也是实心的，但太细，站上去不稳，跳过
            if c in (WOOD, PLANT):
                return None
            return y
        return None

    # 从中心列向两侧交替找，最多扫 240 列（世界宽的 1/13）
    for d in range(0, 240):
        for x in (cx + d, cx - d):
            if x < BORDER or x >= w - BORDER:
                continue
            y = surface(x)
            if y is not None:
                return (x - 4, max(BORDER + 1, y - SPAWN_CLEARANCE))
    return (cx, 20)


# ---------------------------------------------------------------------------
# 读写：地图就是文本
# ---------------------------------------------------------------------------

def to_text(rows, seed=None, style="mixed", note=""):
    """序列化成可读、可 diff、可手改的文本。"""
    h = len(rows)
    w = max(len(r) for r in rows) if rows else 0
    out = ["# 晶胞世界地图 —— 由 scripts/terraingen.py 生成",
           "#",
           "# 这张图既是地形，也是世界种子：同一个 seed 必然长出同一张图。",
           "# 想微调就直接改下面的字符（'.' 空气  '#' 石头  's' 沙  'w' 水",
           "# 'l' 岩浆  'o' 油  'a' 酸  'W' 木  'p' 植物  'g' 火药）。"]
    if note:
        out.append("# %s" % note)
    out += ["", "### meta",
            "seed = %s" % (seed if seed is not None else "?"),
            "width = %d" % w,
            "height = %d" % h,
            "style = %s" % style,
            "", "### palette"]
    for name in sorted(CHAR_OF, key=lambda n: CHAR_OF[n]):
        out.append("'%s' = %s" % (CHAR_OF[name], name))
    out += ["", "### map"]
    out.extend(rows)
    return "\n".join(out) + "\n"


def from_text(text):
    """解析地图文本。返回 ``(字符行列表, meta字典)``。

    格式和图集共用一套骨架（`###` 分节 + 行尾注释），但**不共用代码** ——
    图集那套要做栅格化、帧分组，地图不需要；硬凑在一起只会互相拖累。
    """
    meta = {}
    rows = []
    section = ""
    for raw in text.splitlines():
        line = raw.lstrip()
        # ⚠️ 分节标志必须是 "###" **后面跟空白**（和图集规范一致）。
        # 只判 startswith("###") 会出大问题：石头用的就是 '#'，
        # 一行边框是 120 个 '#'，它**以 ### 开头**，于是整行被当成节标题，
        # section 变成一个乱码字符串，后面所有地图行全被忽略 → 解析出 0 行。
        if line.startswith("###") and (len(line) == 3 or line[3] in " \t"):
            parts = line[3:].split()
            section = parts[0] if parts else ""
            continue
        # ⚠️ **`### map` 节里不认注释**：每一行都是地图数据。
        # 因为石头用的就是 '#'（ASCII 画岩石的老习惯），而边框整行都是石头 ——
        # 一旦在这里做注释判断，整张图会被当成注释吃掉，解析出 0 行。
        # （这个 bug 真发生过：往返测试报"0 行"，因为第一行边框就是 '####...'）
        if section == "map":
            if line.strip():
                rows.append(line.rstrip())
            continue
        if line.startswith("#") or not line.strip():
            continue
        if section == "meta":
            if "=" in line:
                k, v = line.split("=", 1)
                meta[k.strip()] = v.strip()
        elif section == "palette":
            # 用**最后一个**等号切分：字符本身可以是 '='（同图集规范）
            if "=" not in line:
                continue
            left, right = line.rsplit("=", 1)
            ch = left.strip().strip("'\"")
            val = right.strip().split()
            if len(ch) == 1 and val:
                # 只认我们认识的元素名，别的（比如 AI 造的新元素）先记下备用
                meta.setdefault("extra", {})[ch] = val[0]
    return rows, meta


def save(path, text):
    d = os.path.dirname(path)
    if d and not os.path.isdir(d):
        os.makedirs(d)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    return path


def load(path=None):
    """读地图文件。返回 ``(rows, meta)``；文件不存在返回 ``(None, None)``。"""
    path = path or DEFAULT_MAP
    if not os.path.isfile(path):
        return None, None
    with open(path, "r", encoding="utf-8") as f:
        return from_text(f.read())


# ---------------------------------------------------------------------------
# 铺进世界
# ---------------------------------------------------------------------------


def _fit(rows, width, height):
    """把地图裁/补到世界的实际尺寸。

    为什么需要：地图文件是按生成时的尺寸存的，而 `config.py` 里
    `grid_w` / `grid_h` 是可以改的。尺寸对不上时 `set_rect` 会因为
    「给出的 id 个数和区域格数不一致」直接报错 —— 与其让整次铺地形失败，
    不如裁掉多余的、缺的地方补空气。
    """
    out = []
    for y in range(height):
        if y < len(rows):
            r = rows[y][:width]
            if len(r) < width:
                r = r + AIR * (width - len(r))
            out.append(r)
        else:
            out.append(AIR * width)
    return out


def _palette(w, chars):
    """每次按当前世界解析，避免重载后沿用旧 id。"""
    lookup = {}
    for c in chars:
        name = NAME_OF.get(c, "air")
        try:
            lookup[c] = w.id_of(name)
        except (ValueError, KeyError) as exc:
            try:
                from engine import log
            except ImportError:
                log = print
            log("[地形] 元素 %r 不存在（%s），这一层用空气代替" % (name, exc))
            lookup[c] = 0
    return lookup


def make_ids(w, rows):
    """离线工具仍可拿到完整列表。相同尺寸的不同地图不能共用旧内容。"""
    width = max(map(len, rows), default=0)
    table = _palette(w, sorted(set("".join(rows))))
    ids = []
    for row in rows:
        ids.extend(map(table.__getitem__, row))
        ids.extend([0] * (width - len(row)))
    return ids, width, len(rows)


def paint_rows(w, rows, y0, y1):
    """只解码 [y0, y1]，不在第一帧构造整张地图的整数列表。"""
    if not rows:
        return 0
    y0 = max(0, min(len(rows) - 1, y0))
    y1 = max(y0, min(len(rows) - 1, y1))
    batch = rows[y0:y1 + 1]
    if hasattr(w, "set_ascii_rows") and all(r.isascii() and len(r) == w.width for r in batch):
        table = _palette(w, sorted(set("".join(batch))))
        return w.set_ascii_rows(y0, batch, [(ord(c), v) for c, v in table.items()])

    # 非 ASCII 自定义地图和旧版 World 仍走通用接口。
    width = max(map(len, rows))
    ids, _, _ = make_ids(w, [r.ljust(width, AIR) for r in batch])
    return w.set_rect(0, y0, width - 1, y1, ids)


def paint(w, rows):
    """把地图**一次**铺满世界。返回铺了多少格。

    适合"不在乎预算"的场合（自检、离线工具）。游戏里请用 `paint_rows`
    分片铺，见那个函数的说明。
    """
    if not rows:
        return 0
    rows = _fit(rows, w.width, w.height)
    return paint_rows(w, rows, 0, len(rows) - 1)


# ---------------------------------------------------------------------------
# 给 AI 看的摘要
# ---------------------------------------------------------------------------

def describe(rows, cols=96, max_rows=34):
    """把地图缩成一张小字符画 + 统计，塞得进小模型的上下文。

    这解决了"模型看不见世界"的问题：90k 个 u16 它读不懂，
    但一张 96 列的字符画它能读出"左边有海、中间是森林、底下有岩浆"。
    """
    if not rows:
        return "（没有地图）"
    h = len(rows)
    w = max(len(r) for r in rows)
    step_x = max(1, w // cols)
    step_y = max(1, h // max_rows)
    out = []
    for y in range(0, h, step_y):
        line = []
        for x in range(0, w, step_x):
            # 采样一小块里"最显眼"的字符（空气优先被忽略，否则整张图都是点）
            best = AIR
            for dy in range(step_y):
                for dx in range(step_x):
                    yy, xx = y + dy, x + dx
                    if yy < h and xx < len(rows[yy]):
                        c = rows[yy][xx]
                        if c != AIR:
                            best = c
                            break
                if best != AIR:
                    break
            line.append(best)
        out.append("".join(line))

    counts = {}
    for r in rows:
        for c in r:
            counts[c] = counts.get(c, 0) + 1
    total = sum(counts.values()) or 1
    stats = "、".join("%s %d%%" % (NAME_OF.get(c, c), n * 100 // total)
                     for c, n in sorted(counts.items(), key=lambda kv: -kv[1])[:6])

    # 地下空洞率：天空之外还有多少空洞。**这才是"洞多不多"的指标** ——
    # 缩放后的字符画会把小洞穴平均掉，光看图会以为没洞。
    surface = spawn_point(rows)[1]
    under_air = under_all = 0
    for y in range(surface + 4, h):
        row = rows[y]
        for c in row:
            under_all += 1
            if c == AIR:
                under_air += 1
    cave_pct = under_air * 100 // max(1, under_all)
    return "地图 %dx%d：%s\n地下空洞 %d%%\n%s" % (w, h, stats, cave_pct, "\n".join(out))


# ---------------------------------------------------------------------------
# 可玩性检查
# ---------------------------------------------------------------------------

def verify(rows):
    """检查这张图**能不能玩**。返回 (是否通过, [说明...])。"""
    msgs = []
    ok = True
    if not rows:
        return False, ["地图是空的"]

    h = len(rows)
    w = max(len(r) for r in rows)
    msgs.append("尺寸 %dx%d" % (w, h))

    # 1. 行宽一致（不一致会让 set_rect 错位）
    widths = set(len(r) for r in rows)
    if len(widths) != 1:
        ok = False
        msgs.append("[FAIL] 行宽不一致：%s" % sorted(widths))
    else:
        msgs.append("[PASS] 行宽一致（%d）" % widths.pop())

    # 2. 出生点是空气，且脚下有地板
    sx, sy = spawn_point(rows)
    if 0 <= sy < h and 0 <= sx < w:
        if rows[sy][sx] == AIR:
            msgs.append("[PASS] 出生点是空气")
        else:
            ok = False
            msgs.append("[FAIL] 出生点是 %r，出生点会卡在方块里" % rows[sy][sx])
        floor = None
        drop = 0
        for dy in range(1, SPAWN_CLEARANCE + 10):
            ty = sy + dy
            if ty < h and rows[ty][sx] != AIR:
                floor = rows[ty][sx]
                drop = dy
                break
        if floor:
            msgs.append("[PASS] 出生点下方 %d 格是地面（%s）" % (drop, NAME_OF.get(floor, floor)))
        else:
            ok = False
            msgs.append("[FAIL] 出生点下方 %d 格都没有地面，出生点会一直往下掉" % (SPAWN_CLEARANCE + 10))
    else:
        ok = False
        msgs.append("[FAIL] 出生点越界")

    # 2b. 出生点必须在**地表**，不能在地下
    if 0 <= sx < w and sy > BORDER:
        above_air = sum(1 for ty in range(BORDER, sy) if rows[ty][sx] == AIR)
        sky_ratio = above_air * 100 // max(1, sy - BORDER)
        if sky_ratio >= 80:
            msgs.append("[PASS] 出生点在地表（头顶 %d%% 是天空）" % sky_ratio)
        else:
            ok = False
            msgs.append("[FAIL] 出生点在地下（头顶只有 %d%% 是天空）" % sky_ratio)

    # 3. 边界必须是实心
    leak = 0
    for x in range(w):
        if rows[0][x] == AIR or rows[h - 1][x] == AIR:
            leak += 1
    for y in range(h):
        if rows[y][0] == AIR or rows[y][w - 1] == AIR:
            leak += 1
    if leak == 0:
        msgs.append("[PASS] 四周封闭，东西掉不出去")
    else:
        ok = False
        msgs.append("[FAIL] 边界有 %d 处漏空" % leak)

    # 4. 比例与多样性
    counts = {}
    for r in rows:
        for c in r:
            counts[c] = counts.get(c, 0) + 1
    total = w * h
    air = counts.get(AIR, 0) * 100 // total
    solid_chars = {STONE, SAND, SANDSTONE, SNOW, ICE, HELLROCK, CLOUD,
                   MOSS, CRYSTAL, GLOWSTONE, COPPER, IRON, GOLD,
                   VINE, MUSHROOM, WOOD, PLANT, MUD, ASH, GUNPOWDER}
    solid = sum(counts.get(c, 0) for c in solid_chars) * 100 // total
    water_pct = counts.get(WATER, 0) * 100 // total
    msgs.append("空气 %d%% · 实心 %d%% · 水 %d%%" % (air, solid, water_pct))
    if air < 12:
        ok = False
        msgs.append("[FAIL] 空气太少（%d%%），像个实心砖" % air)
    if solid < 15:
        ok = False
        msgs.append("[FAIL] 实心太少（%d%%），像个空盒子" % solid)

    kinds = len([c for c in counts if c != AIR])
    msgs.append("[%s] 出现了 %d 种材料" % ("PASS" if kinds >= 8 else "WARN", kinds))
    if kinds < 8:
        ok = False
        msgs.append("[FAIL] 材料种类太少（%d < 8），地下生态没铺开" % kinds)

    # 5. 特征结构：海洋 / 空岛 / 地狱
    if counts.get(WATER, 0) >= w:
        msgs.append("[PASS] 海洋/湖泊有水（%d 格，%d%%）" % (counts.get(WATER, 0), water_pct))
    else:
        ok = False
        msgs.append("[FAIL] 水太少（%d 格），海洋没有成形" % counts.get(WATER, 0))
    if counts.get(CLOUD, 0) > 0:
        msgs.append("[PASS] 浮空岛存在（云石 %d）" % counts.get(CLOUD, 0))
    else:
        ok = False
        msgs.append("[FAIL] 没有浮空岛")
    if counts.get(HELLROCK, 0) > 0 and counts.get(LAVA, 0) > 0:
        msgs.append("[PASS] 地狱层存在（地狱岩 %d · 岩浆 %d）"
                    % (counts.get(HELLROCK, 0), counts.get(LAVA, 0)))
    else:
        ok = False
        msgs.append("[FAIL] 地狱层缺失")
    return ok, msgs

# ---------------------------------------------------------------------------
# 自检与命令行
# ---------------------------------------------------------------------------

def _selftest():
    print("terraingen 自检")
    fails = 0

    # 1. 确定性
    a = generate(120, 70, seed=42)
    b = generate(120, 70, seed=42)
    c = generate(120, 70, seed=43)
    same = a == b
    diff = a != c
    print("  [%s] 同种子结果一致" % ("PASS" if same else "FAIL"))
    print("  [%s] 换种子结果不同" % ("PASS" if diff else "FAIL"))
    fails += (not same) + (not diff)

    # 2. 往返：生成 → 文本 → 解析，必须一模一样
    text = to_text(a, seed=42)
    rows2, meta = from_text(text)
    rt = rows2 == a
    print("  [%s] 文本往返无损（%d 行，meta.seed=%s）"
          % ("PASS" if rt else "FAIL", len(rows2), meta.get("seed")))
    fails += (not rt)

    # 3. 可玩性
    ok, msgs = verify(a)
    for m in msgs:
        print("    " + m)
    print("  [%s] 可玩性检查" % ("PASS" if ok else "FAIL"))
    fails += (not ok)

    # 4. describe 能压得足够小（要塞进 4K 上下文）
    d = describe(a, cols=96, max_rows=34)
    lines = d.count("\n") + 1
    small = lines <= 40
    print("  [%s] 摘要只有 %d 行（AI 看的）" % ("PASS" if small else "FAIL", lines))
    fails += (not small)

    # 5. 四种风格都能长出来
    for st in STYLES:
        r = generate(100, 60, seed=7, style=st)
        ok2, _ = verify(r)
        print("  [%s] 风格 %-7s 可玩" % ("PASS" if ok2 else "FAIL", st))
        fails += (not ok2)

    # 同样的尺寸和字符集合也可以是两张完全不同的地图。
    class TestWorld:
        @staticmethod
        def id_of(name):
            return {"air": 0, "stone": 1}[name]

    w = TestWorld()
    old = make_ids(w, ["#.", ".#"])[0]
    new = make_ids(w, [".#", "#."])[0]
    fresh = old == [1, 0, 0, 1] and new == [0, 1, 1, 0]
    print("  [%s] 同尺寸换图不沿用旧格子" % ("PASS" if fresh else "FAIL"))
    fails += not fresh

    print("\n%s" % ("全部通过。" if fails == 0 else "有 %d 项失败。" % fails))
    return 0 if fails == 0 else 1


def _cmd_new(argv):
    seed = 0
    style = "mixed"
    rest = argv[2:]          # argv[1] 是命令名 "new" 本身
    if rest:
        try:
            seed = int(rest[0])
            rest = rest[1:]
        except ValueError:
            pass
    if rest:
        style = rest[0]
    # 默认尺寸和 config.py 保持一致（世界 3200×640，不是一屏）
    w = int(os.environ.get("JINGBAO_MAP_W", "3200"))
    h = int(os.environ.get("JINGBAO_MAP_H", "640"))
    print("生成中：%dx%d  seed=%s  style=%s" % (w, h, seed, style))
    rows = generate(w, h, seed=seed, style=style)
    ok, msgs = verify(rows)
    for m in msgs:
        print("  " + m)
    if not ok:
        print("这张图没过检查，仍然写出来了（你可以手改）：")
    p = save(DEFAULT_MAP, to_text(rows, seed=seed, style=style))
    print("已写入 %s（%d KB）" % (p, os.path.getsize(p) // 1024))
    print()
    print(describe(rows, cols=100, max_rows=32))
    return 0


def _cmd_show(argv):
    rows, meta = load()
    if rows is None:
        print("还没有地图：%s" % DEFAULT_MAP)
        print("先跑：python scripts/terraingen.py new 12345")
        return 1
    print("seed=%s style=%s" % (meta.get("seed"), meta.get("style")))
    print(describe(rows, cols=110, max_rows=40))
    return 0


def _cmd_verify(argv):
    rows, meta = load()
    if rows is None:
        print("没有地图文件")
        return 1
    ok, msgs = verify(rows)
    for m in msgs:
        print("  " + m)
    print("结论：%s" % ("可以玩" if ok else "有问题"))
    return 0 if ok else 1


def _main(argv):
    if len(argv) <= 1:
        return _selftest()
    cmd = argv[1]
    if cmd == "new":
        return _cmd_new(argv)
    if cmd == "show":
        return _cmd_show(argv)
    if cmd == "verify":
        return _cmd_verify(argv)
    print(__doc__)
    return 1


if __name__ == "__main__":
    sys.exit(_main(sys.argv))
