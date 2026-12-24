# -*- coding: utf-8 -*-
"""
史莱姆（敌人）—— 图集在 sprites/slime.txt，行为在下面的 @sprite_behavior
======================================================================

这是 v0.9 之后的「可玩」版本：史莱姆是 `team="enemy"`，有 24 点血，
碰到玩家会造成 8 点接触伤害（冷却 0.8 秒，在 Rust 里结算）。

玩家怎么打它：
* 左键朝鼠标方向发**火花弹**（12 伤害，命中地形留火）；
* 或者把它推进岩浆/火里 —— 精灵被 `molten`/`burning` 材质碰到 0.8 秒就会烧死。

行为脚本只做两件事：**看见玩家就追**，看不见就自己晃。追击的移动/跳跃
都走 `w.sprite_set_velocity` / `w.sprite_jump`，和玩家用同一套物理。

热重载：改图集或本文件 → F5 → 造型/行为换新，**场上的史莱姆还在**。
"""

from engine import log, on_tick, randint, sprite, sprite_behavior

import waves

# 敌人：24 血、接触伤害 8、`team="enemy"` 才会和玩家敌对。
slime = sprite(
    "slime",
    atlas="slime",
    gravity=520.0,
    walk=26.0,
    jump=55.0,
    ai="none",
    hp=24.0,
    damage=8.0,
    team="enemy",
)

MAX_SLIMES = 24


# ---------------------------------------------------------------------------
# 放怪
# ---------------------------------------------------------------------------

def _surface_y(w, x):
    sky = ("air", "cloud", "steam", "smoke", "fire")
    for y in range(8, w.height):
        if w.get(x, y) not in sky:
            return y
    return w.height


def _drop_near(w, x, n, y=None):
    """在 `x` 附近放 `n` 只。`y` 缺省时用那一列的地表；给了就贴着 `y` 放
    （玩家可能在地下，追着他刷才打得到人）。"""
    placed = 0
    base_y = y if y is not None else None
    for i in range(n):
        xx = x + randint(-30, 30) + i * 4
        if xx < 4 or xx > w.width - 4:
            continue
        if base_y is not None:
            yy = max(8, int(base_y) - 8)
        else:
            yy = _surface_y(w, xx) - 6
            if yy < 40 or yy > w.height - 40:
                continue
        if w.spawn("slime", xx, yy):
            placed += 1
    return placed


@on_tick
def spawn_waves(w, tick, dt):
    """开局在地表放 6 只；之后每 10 秒在玩家附近补 2 只（有上限）。

    整个波次都受「自动刷怪」开关管（`scripts/waves.py`，UI 入口在
    AI 工坊面板）—— 关掉之后连开局那 6 只也不会刷。
    """
    if tick < 200:
        return
    if not waves.auto():
        return
    if w.sprite_count("slime") >= MAX_SLIMES:
        return
    if tick == 200:
        cx = w.width // 2
        if _drop_near(w, cx, 6):
            log(u"史莱姆：%d 只（左键开枪打它们，F 切编辑模式）" % w.sprite_count("slime"))
        return
    if tick % 600 != 0:
        return
    pid = w.player_id()
    if pid == 0:
        return
    px, py, _, _, _ = w.sprite_state(pid)
    _drop_near(w, int(px), 2, py)


# ---------------------------------------------------------------------------
# 行为：看见玩家就追
# ---------------------------------------------------------------------------

@sprite_behavior("slime", interval=4)
def slime_think(w, sid):
    x, y, vx, vy, grounded = w.sprite_state(sid)
    pid = w.player_id()
    if pid != 0:
        px = w.sprite_state(pid)[0]
        dx = px - x
        if abs(dx) < 260:
            speed = 26.0 if dx > 0 else -26.0
            w.sprite_set_velocity(sid, speed, vy)
            if grounded and abs(dx) < 60 and randint(0, 2) == 0:
                w.sprite_jump(sid, 70.0)
            return
    # 没玩家 / 太远：自己晃
    if grounded and randint(0, 30) == 0:
        w.sprite_set_velocity(sid, float(randint(-20, 20)), vy)


#: 注意：这里**没有** `@on_key("KeyB")` 了。
#: `B` 是阵系统的「换笔」（hooks/60_arrays.py），两边都绑会一次触发两件事。
#: 召怪走自动波次（每 10 秒 2 只）或「Esc → AI 工坊」。

