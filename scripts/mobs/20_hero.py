# -*- coding: utf-8 -*-
"""主角 / 阵师
============

一个会走、会跳、会被烧死的角色。它存在的唯一目的是给这个沙盘一个**身体**：
没有身体，"危险"就只是画面上的火；有了身体，走进火里会死，阵才值得画。

为什么不把它做成 Rust 侧的东西
------------------------------
精灵层（`src/sprite/`）已经有位置、速度、重力、落地判定和 AABB 碰撞了。
这里要加的只有「按键 → 速度」这一条规则，而它随时会改（手感就是改出来的），
放在 Python 里改一行存盘按 F5 就生效，连编译都不用。

图集不是图片
------------
造型在 `scripts/sprites/hero.txt`，是一张 ASCII 字符画。改完 F5 立刻变，
而且**不会丢实例**（重载按类型名保留）—— 所以调手感的时候人还在原地。
"""

from engine import log, on_start, on_tick, play, sprite, sprite_behavior

#: 声明一种精灵。`ai="none"` = 不用内核的随机游走，一切交给下面的行为脚本。
#: `team="player"` 让内核把它认成玩家：镜头跟随、受伤、死亡重生（1.5 秒后）都靠它。
#:
#: `size` 是**碰撞盒**，刻意比图集（7×11）窄：洞穴是 3~5 格宽的隧道，
#: 7 格宽的盒子会被卡在任何一个拐角 —— 症状就是「按 A/D 有速度但人不动」。
sprite(
    "hero",
    atlas="hero",
    fps=4,
    gravity=1200.0,
    ai="none",
    size=(4, 9),
    hp=100.0,
    damage=0.0,
    team="player",
)

#: 碰撞盒（格）。`_find_spawn` 要按它来找空腔，否则会把人放进石头里。
BODY_W, BODY_H = 4, 9

#: 移动手感（格 / 秒，格 / 秒²）
WALK = 58.0
JUMP = 235.0

#: 出生点（由 `_find_spawn` 找出来）
_spawn = [None]

#: 死过几次
_deaths = [0]

#: 地形铺好了没有（没铺好就放人 = 人会直接掉到世界底）
_ready = [False]

#: 上一次「有没有主角」，用来检测死亡（本 tick 有、下 tick 没有 = 死了）
_was_alive = [False]

#: 是否已经放过第一只。**只负责开局放一次的**；死了之后由内核
#: （`SpriteWorld::note_player_dead` + `respawn_t`）在出生点重生，
#: 这边再放会变成「一次死两个人」。
_spawned = [False]


def _find_spawn(w):
    """找一块能站人的**地表**：脚下是固体，头顶 10 行是天空。

    为什么优先地表而不是洞穴：洞穴是 3~5 格宽的隧道，4×9 的身体虽然能塞进去，
    但拐两个弯就卡死（玩家会以为「走路坏了」）。地表是开阔的，走路、跳跃、
    和史莱姆打架都在这里发生 —— 这也是这一版要的「可玩」。

    判据是**整块盒子**（BODY_W×BODY_H，左右各留 1 格）都在天空里，
    不是单点判定：只查一格的话，人会被塞进岩石缝里，动都动不了还不报错。
    """
    sky = ("air", "cloud", "steam", "smoke", "fire")
    mid = w.width // 2
    # 从中央偏右 120 格开始找：史莱姆第一波刷在 `mid ± 30`（见 10_slime.py），
    # 主角如果也生在中央，落地就被围殴 —— 实测 5 秒内连死三次。
    start = mid + 120
    need_w = BODY_W + 2
    need_h = BODY_H + 1
    # 步长 2 格往两边找：地表是很平的，没必要逐列扫。
    # （逐列 + 逐行 + 整盒检查在 3200 宽的世界里会把 Python 预算打穿，
    #   实测主角要等到 1300+ tick 才出生，玩家会以为「人没了」。）
    for off in range(0, min(240, mid), 2):
        for x in (start + off, start - off, mid - off):
            if x < 8 or x + need_w >= w.width - 4:
                continue
            y = 8
            while y < 240 and w.get(x + 2, y) in sky:
                y += 1
            if y >= 240:
                continue
            top = y - need_h
            if top < 4:
                continue
            ok = True
            for dy in range(need_h):
                for dx in range(need_w):
                    if w.get(x + dx, top + dy) not in sky:
                        ok = False
                        break
                if not ok:
                    break
            if ok:
                return (x + 1, top + 1)
    return (mid, 20)


def _spawn_hero(w):
    if _spawn[0] is None:
        _spawn[0] = _find_spawn(w)
    x, y = _spawn[0]
    sid = w.spawn("hero", float(x), float(y))
    if sid is None:
        log("[主角] 生成失败（精灵表里没有 hero？）")
        return
    log("[主角] HERO spawn (%d, %d)" % (x, y))
    play("bling", volume=0.45, speed=1.4)


@on_tick
def hero_tick(w, tick, dt):
    """世界的「有没有人」由这里管：地形好了就放人；人没了就补一个。"""
    if not _ready[0]:
        # ⚠️ 不能「一看见石头就放人」：地形是从上往下、每 tick 铺 6 行刷出来的，
        # 刷到第 2 行时石头数就 > 400 了。这时候放人，他会从**还没生成的下半张地图**
        # 里一路掉下去，最后停在某个随机的洞里 —— 而且镜头跟着他跑，
        # 玩家看到的是「出生在莫名其妙的地方」。
        #
        # 所以等到 150 tick（铺完只要 ~107 tick，留足余量）再放，
        # 并且用石头数兜底（世界太小时 tick 到了也说明不了什么）。
        if tick >= 150 and w.count("stone") > 20000:
            _ready[0] = True
            _spawn[0] = None
        else:
            return

    n = w.sprite_count("hero")
    if n == 0:
        if _was_alive[0]:
            _deaths[0] += 1
            _was_alive[0] = False
            log("[主角] HERO dead n=%d（火/岩浆/酸/敌人 都会杀人；1.5 秒后自动重生）" % _deaths[0])
            play("boom", volume=0.5, speed=0.6)
        # 只放第一次；之后的重生是内核的事（见 SpriteWorld::note_player_dead）。
        if not _spawned[0]:
            _spawned[0] = True
            _spawn_hero(w)
    else:
        _was_alive[0] = True


@sprite_behavior("hero", interval=1)
def hero_think(w, sid):
    """每 tick 给主角一个速度。这就是全部的手感。"""
    st = w.sprite_state(sid)
    if st is None:
        return
    x, y, vx, vy, grounded = st

    ax = 0.0
    # 只用 A / D，**不用方向键**：方向键是镜头平移（`render::CAMERA_PAN_KEYS`），
    # 拿它走路会出现「一按 ← 人往左走、镜头同时往左飘」的双重位移。
    # 也不用空格：空格是引擎的暂停键（`input.rs`），拿它跳会一边跳一边暂停。
    if w.key_down("KeyA"):
        ax -= 1.0
    if w.key_down("KeyD"):
        ax += 1.0

    # 只写 vx，vy 原样回写：引擎每步都会加一次重力，
    # 如果这里把 vy 写成 0，人就永远不会下落了。
    w.sprite_set_velocity(sid, ax * WALK, vy)

    if grounded and w.key_down("KeyW"):
        w.sprite_jump(sid, JUMP)
        # 注意：这里**不能**用 `play()`。`play()` 靠钩子把当前世界记进 `_world`，
        # 而 `@sprite_behavior` 不是钩子 —— 它拿到的 world 是参数 `w`。
        # 用 `play()` 会抛 RuntimeError（这个坑我踩了，日志里一堆 traceback）。
        w.play("jump", 0.22, 1.0, False)
