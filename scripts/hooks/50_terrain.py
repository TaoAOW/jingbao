# -*- coding: utf-8 -*-
"""把 `scripts/maps/world.txt` 铺成世界地形。

这个文件很薄：**读地图 → 分帧铺开**。生成算法在 `terraingen.py` 里，
因为生成是**离线**的（命令行跑一次，写成文本），运行期只负责解析和铺开。

为什么是「分帧铺」而不是「在 on_start 里一次铺完」
================================================

这是这个文件最重要的一段注释，因为它踩了两次同一个坑。

所有脚本回调共享每帧 `python_budget_ms`（默认 2.5 ms）的预算，
**超了就会把同一帧里排在后面的回调整条跳过**（不是截断，是整条不执行）。

第一版我在 `on_start` 里一次铺 9 万格。实测日志：

    [脚本] 中央石台已就位
    on_start 钩子：成功 3 个，报错 0 个      ← 我注册了 4 个

我的钩子**被饿死了**，而且它排在最后，所以每次都是它被牺牲。
症状极具迷惑性：地形**时有时无** —— 换个跑法就"成功 4 个"，
屏幕上就正常了。而失败那次日志里连一行错误都没有。

所以要反过来利用"每帧都有新预算"这件事：

* 每 tick 铺 6 行，默认地图每批 19200 格。只对本批解析材质编号。
* 铺完就停。按 `N` 会重跑 on_start 并显式请求重铺，单独清空不会触发。
* 仅在模块第一次运行时用石头数量判断是否保留热重载前的地形。
"""

import os

import terraingen
from engine import log, on_start, on_tick

#: 没有地图文件时，用这个种子现生成一张（保证开箱即用）
DEFAULT_SEED = 20260103

#: 每个 tick 铺多少行。
#: 改动这个值时同步更新 src/bench.rs 的分批大小，以便复测每批耗时。
ROWS_PER_TICK = 6

#: 判断"世界还是空壳"的阈值（石头格子数）
EMPTY_STONE = 100

# ---------------------------------------------------------------------------
# 加载期：把地图读进来（不受每帧预算限制）
# ---------------------------------------------------------------------------

_rows = None
_meta = {}
_origin = "?"

try:
    _rows, _meta = terraingen.load()
    if _rows:
        _origin = "文件"
except Exception as exc:      # noqa: BLE001
    log("[地形] 读地图失败：%s" % exc)

if not _rows:
    # 第一次跑：生成一张并写下来，下次就直接用文件了。
    try:
        _w = int(os.environ.get("JINGBAO_MAP_W", "3200"))
        _h = int(os.environ.get("JINGBAO_MAP_H", "640"))
        _rows = terraingen.generate(_w, _h, seed=DEFAULT_SEED, style="mixed")
        terraingen.save(terraingen.DEFAULT_MAP,
                        terraingen.to_text(_rows, seed=DEFAULT_SEED, style="mixed"))
        _meta = {"seed": str(DEFAULT_SEED), "style": "mixed"}
        _origin = "新生成"
        log("[地形] 没有地图文件，已按种子 %s 生成并写入 %s"
            % (DEFAULT_SEED, terraingen.DEFAULT_MAP))
    except Exception as exc:  # noqa: BLE001
        log("[地形] 生成地图失败：%s（这一局没有地形）" % exc)

#: 铺到第几行了
_next_row = [0]
_size_warned = [False]
_first_tick = [True]
#: `on_start` 请求重铺（按 N 重建地形会走 on_start）
_repaint = [False]


def _stone_count(w):
    try:
        return w.count("stone")
    except Exception:      # noqa: BLE001
        return 0


@on_start
def terrain_on_start(w):
    """按 `N` 重建地形时会重跑这里 → 请求重铺。

    这个钩子只做一次赋值，但它**仍然可能被预算跳过**（前面的钩子吃光
    2.5 ms 的话），所以下面 `terrain_tick` 里还有一道判断兜着。
    """
    _repaint[0] = True


@on_tick
def terrain_tick(w, tick, dt):
    """每帧铺一小段。铺完之后变成一次极便宜的"要不要重铺"检查。"""
    if not _rows:
        # 没有地图可铺（尺寸对不上、读图失败……）。
        return

    # 尺寸对不上就别硬铺：set_rect 会因为"id 个数和区域格数不一致"报错，
    # 而那个报错信息对使用者毫无帮助。这里直接说清该怎么办。
    if len(_rows) != w.height or len(_rows[0]) != w.width:
        if not _size_warned[0]:
            _size_warned[0] = True
            log(u"[地形] ⚠ 地图是 %dx%d，世界是 %dx%d —— 尺寸不一致。"
                u"改 config.py 或重新生成：python scripts/terraingen.py new <种子>"
                % (len(_rows[0]), len(_rows), w.width, w.height))
        return

    h = len(_rows)

    # 本模块实例的第一个 tick：判断"要不要铺"。
    #
    # ⚠️ 这一步是**热重载 bug 的修复**，很关键：
    # 热重载会重新执行这个模块，`_next_row` 归零。如果不加判断，
    # 每按一次 F5（脚本请求的重载也一样），
    # 整张地图就会从第 0 行重铺一遍 —— 你看到的"整个世界刷新了"，
    # 而且已经挖开的洞、走过的痕迹全被覆盖掉。
    #
    # 判断依据：世界里已经有大量石头 = 地形还在 = 不用铺。
    if _first_tick[0]:
        _first_tick[0] = False
        if not _repaint[0] and _stone_count(w) > EMPTY_STONE:
            _next_row[0] = h
            log(u"[地形] 检测到世界已有地形（热重载），跳过重铺")
            return
        # **重铺标记必须在这里消费掉。**
        #
        # 它原本只在下面「铺完了」那个分支里被清，于是启动时的第一次铺结束
        # 之后标记**还亮着** —— 下一 tick 立刻又从头铺一遍。整张地图白铺两遍：
        # 多花 107 个 tick，而且第二遍会把已经挖开的洞、走过的痕迹
        # 全部填回去。
        #
        # 症状很难查：日志里两条「地图铺完」，画面看着也正常，
        # 只是每次启动会莫名其妙地"世界刷新一次"。
        _repaint[0] = False

    # 铺完了：只有 on_start 明确要求重铺时才从头来
    if _next_row[0] >= h:
        if not _repaint[0]:
            return
        _repaint[0] = False
        log(u"[地形] 重建地形，重新铺开地图")
        _next_row[0] = 0

    y0 = _next_row[0]
    y1 = min(h - 1, y0 + ROWS_PER_TICK - 1)
    try:
        terraingen.paint_rows(w, _rows, y0, y1)
    except Exception as exc:      # noqa: BLE001
        log("[地形] 铺第 %d~%d 行失败：%s" % (y0, y1, exc))
        _next_row[0] = h          # 别每帧刷屏
        return
    _next_row[0] = y1 + 1

    if _next_row[0] >= h:
        log(u"[地形] %s地图铺完：%dx%d（seed=%s style=%s）"
            % (_origin, w.width, w.height,
               _meta.get("seed", "?"), _meta.get("style", "?")))
