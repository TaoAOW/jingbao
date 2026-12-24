# -*- coding: utf-8 -*-
"""
spritesmith —— 用代码「长」出精灵图集（ASCII），给 AI 工坊造物用
=================================================================

不画图片、不依赖图形库：给定（种子, 形状, 配色, 尺寸），输出一张
**可以直接喂给 `w.sprite_define()`** 的 ASCII 图集文本。

    >>> import spritesmith
    >>> print(spritesmith.make(seed=7, shape="imp", palette="ember"))
    ### meta
    ...

三个形状（blob 团子 / imp 小恶魔 / spider 蜘蛛）和五套配色
（ember / moss / frost / void / gold）都是**参数**，所以同一个
生成器能造出一整排不同的怪。

设计上只做三件事：
1. 用椭圆/多边形拼一个「身体掩码」；
2. 身体边缘描一圈深色轮廓（像素画的读感一半靠轮廓）；
3. 上半部打高光、按比例放两只眼睛。

它是纯函数（同 seed 同输出），所以工坊造物可以复现，也可以单测。
"""

import random

#: 由暗到亮的五档色（第 0 档是描边，第 5 档是白光）。
PALETTES = {
    "ember": ("#160b08", "#5a1e10", "#c8481a", "#ff9a3c", "#ffe9b0", "#ffffff"),
    "moss": ("#0a1410", "#1f4a2c", "#3f8f4a", "#86d06a", "#e6ffc0", "#ffffff"),
    "frost": ("#0a1020", "#1d3a66", "#3f7fbf", "#8fd8ff", "#eaffff", "#ffffff"),
    "void": ("#0d0814", "#33184a", "#6a2f8f", "#c06aff", "#f0d0ff", "#ffffff"),
    "gold": ("#1a1206", "#5a3c0a", "#a87412", "#f0c040", "#fff3b0", "#ffffff"),
}

SHAPES = ("blob", "imp", "spider")


def recipe(seed=None):
    """随机一份「敌人配方」（确定性；`seed=None` 时用系统随机）。"""
    if seed is None:
        seed = random.randrange(1, 10**6)
    rnd = random.Random(seed)
    return {
        "seed": int(seed),
        "shape": rnd.choice(SHAPES),
        "palette": rnd.choice(sorted(PALETTES)),
        "size": (rnd.randint(7, 11), rnd.randint(7, 11)),
        "hp": rnd.randint(12, 40),
        "damage": rnd.randint(3, 9),
        "walk": rnd.randint(14, 34),
    }


# ---------------------------------------------------------------------------
# 身体掩码
# ---------------------------------------------------------------------------

def _blob(w, h):
    m = [[False] * w for _ in range(h)]
    cx = (w - 1) / 2.0
    cy = (h - 1) / 2.0
    rx = max(1.0, w * 0.40)
    ry = max(1.0, h * 0.40)
    for y in range(h):
        for x in range(w):
            dx = (x - cx) / rx
            dy = (y - cy) / ry
            if dx * dx + dy * dy <= 1.0:
                m[y][x] = True
    return m


def _imp(w, h):
    m = _blob(w, h)
    # 两只角：头顶两侧各竖两格
    if h >= 5 and w >= 5:
        for x in (2, w - 3):
            for y in (0, 1):
                if 0 <= x < w and y < h:
                    m[y][x] = True
    return m


def _spider(w, h):
    m = [[False] * w for _ in range(h)]
    # 小身体
    cx = (w - 1) / 2.0
    cy = (h - 1) / 2.0
    for y in range(h):
        for x in range(w):
            dx = (x - cx) / max(0.1, w * 0.3)
            dy = (y - cy) / max(0.1, h * 0.3)
            if dx * dx + dy * dy <= 1.0:
                m[y][x] = True
    # 三条腿（两侧各三层，向外伸一格）
    for y in (int(h * 0.25), int(h * 0.5), int(h * 0.75)):
        yy = min(h - 1, max(0, y))
        for x in range(w):
            if m[yy][x]:
                if x > 0:
                    m[yy][x - 1] = True
                if x < w - 1:
                    m[yy][x + 1] = True
                break
    return m


_SHAPES = {"blob": _blob, "imp": _imp, "spider": _spider}


# ---------------------------------------------------------------------------
# 掩码 → 字符网格
# ---------------------------------------------------------------------------

def _render(mask, w, h, eye_dy=0.0):
    grid = [["." for _ in range(w)] for _ in range(h)]
    # 1) 轮廓：身体外面的相邻格画 '#'
    for y in range(h):
        for x in range(w):
            if mask[y][x]:
                continue
            near = False
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    nx, ny = x + dx, y + dy
                    if 0 <= nx < w and 0 <= ny < h and mask[ny][nx]:
                        near = True
            if near:
                grid[y][x] = "#"
    # 2) 身体：上半偏左打高光
    body_rows = [y for y in range(h) if any(mask[y])]
    if body_rows:
        top = body_rows[0]
        bottom = body_rows[-1]
        for y in range(h):
            for x in range(w):
                if not mask[y][x]:
                    continue
                t = (y - top) / max(1.0, (bottom - top))
                if t < 0.35:
                    grid[y][x] = "O"
                else:
                    grid[y][x] = "o"
    # 3) 眼睛：身体上半部、左右各一只
    if body_rows:
        ey = body_rows[0] + max(1, (len(body_rows) // 3) + int(eye_dy))
        ey = min(h - 1, max(0, ey))
        xs = [x for x in range(w) if mask[ey][x]]
        if len(xs) >= 3:
            ex1 = xs[max(0, len(xs) // 2 - 2)]
            ex2 = xs[min(len(xs) - 1, len(xs) // 2 + 1)]
            for ex in (ex1, ex2):
                if 0 <= ey < h:
                    grid[ey][ex] = "="
    return ["".join(row) for row in grid]


def make(seed=0, shape="blob", palette="moss", size=(9, 9), **_ignored):
    """生成一张图集文本（三帧：idle_0 / idle_1 / air_0）。"""
    shape = shape if shape in _SHAPES else "blob"
    palette = palette if palette in PALETTES else "moss"
    w, h = [max(5, min(16, int(v))) for v in size]
    mask = _SHAPES[shape](w, h)
    base = _render(mask, w, h, 0.0)
    # 呼吸/跳跃靠**整帧位移**，不靠改身体：这样三帧的轮廓永远一致，
    # 动起来才像同一个东西在上下动，而不是每帧换一个怪。
    idle0 = base
    idle1 = ["." * w] + base[:-1] if h > 1 else base
    air = base[1:] + ["." * w] if h > 1 else base

    def block(name, rows):
        return "### frame %s\n%s\n" % (name, "\n".join(rows))

    return (
        "### meta\nfps = 6\n\n"
        "### palette\n"
        "'.' = none\n"
        "'#' = %s\n"
        "'o' = %s\n"
        "'O' = %s\n"
        "'=' = %s\n\n"
        "%s\n%s\n%s"
        % (
            PALETTES[palette][0],
            PALETTES[palette][2],
            PALETTES[palette][3],
            PALETTES[palette][5],
            block("idle_0", idle0).strip(),
            block("idle_1", idle1).strip(),
            block("air_0", air).strip(),
        )
    )


def _main(argv):
    if len(argv) > 1 and argv[1] == "demo":
        import os
        here = os.path.dirname(os.path.abspath(__file__))
        path = os.path.join(here, "sprites", "forged_demo.txt")
        text = make(seed=7, shape="imp", palette="ember", size=(9, 9))
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text + "\n")
        print("written:", path)
        return 0
    print(make(seed=7, shape="imp", palette="ember", size=(9, 9)))
    return 0


if __name__ == "__main__":
    import sys

    sys.exit(_main(sys.argv))
