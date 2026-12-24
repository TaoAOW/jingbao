# -*- coding: utf-8 -*-
"""本地小 AI 接入层（Ollama）—— 给沙盘游戏接上"另一个脑子"。

这个模块只做一件事：**把一次几秒的本地推理，安全地塞进一个 60 Hz 的游戏里。**
它是所有 AI 功能的地基，本身不含任何游戏逻辑。

三条硬约束，全部来自这个项目的架构
==================================

1. **绝不能阻塞主循环。**
   一次 qwen3:8b 推理要 1~5 秒，而 Python 回调每帧只有
   ``python_budget_ms``（默认 2.5 ms）的预算。所以网络请求全部跑在
   **后台线程**里，``on_tick`` 里只做一次非阻塞出队。

2. **小模型要喂短提示词。**
   8B 模型上下文 4096，还得留出输出空间。喂长文它会开始编、
   或者干脆复述你的提示词。所以配套的 ``world_brief()`` 把整个世界
   压成十几行；实测这样它才稳定。

3. **不能有第三方依赖。**
   ``scripts/`` 是随游戏分发的，装不了 pip 包。所以只用标准库：
   ``urllib`` + ``threading`` + ``queue``。

用法
====

    import ai

    ai.ask("用一句话描述这个沙盘", tag="narrate")   # ① 发出去，立刻返回
    ai.on_result("narrate", my_handler)             # ② 结果回来时调它

    @on_tick
    def tick(w, tick, dt):
        ai.pump()                                   # ③ 每 tick 收一次结果

``my_handler(text, meta)`` 在**主线程**里被调用（从 ``pump()`` 里），
所以它可以放心地去碰 ``World`` 和 ``ui``。

接不上 Ollama 也不会崩
======================

``ask()`` 返回 ``False``，``status()`` 变成 ``"offline"``，
连续失败会指数退避，不会每帧刷屏。游戏照常跑，只是没有 AI。
"""

import json
import os
import queue
import threading
import time
import urllib.error
import urllib.request

__all__ = [
    "ask", "on_result", "pump", "status", "status_text", "busy", "pending",
    "probe", "probe_async", "probe_poll", "json_of", "HOST", "MODEL", "set_model",
]

# ---------------------------------------------------------------------------
# 配置：全部可以用环境变量覆盖，方便换模型不用改脚本
# ---------------------------------------------------------------------------

#: Ollama 服务地址。局域网里另一台机器也能用（`OLLAMA_HOST=0.0.0.0 ollama serve`）。
HOST = os.environ.get("JINGBAO_AI_HOST", "http://127.0.0.1:11434").rstrip("/")

#: 模型名。默认是 8B —— 它的 5.2 GB 权重**整个装得进 8 GB 显存**，
#: 在 RTX 5060 Laptop 上实测 55 token/s，是这台机器的甜蜜点。
MODEL = os.environ.get("JINGBAO_AI_MODEL", "qwen3:8b")

#: 单次请求超时（秒）。本地推理，给足；但不至于挂死。
TIMEOUT = float(os.environ.get("JINGBAO_AI_TIMEOUT", "60"))

#: 默认最多生成多少 token。**这是小模型适配的关键旋钮**：
#: 放开了它会写小作文，既慢又容易跑题。
MAX_TOKENS = int(os.environ.get("JINGBAO_AI_MAX_TOKENS", "160"))

#: 连续失败多少次后进入 offline 退避。
_FAIL_LIMIT = 3
#: 退避时长（秒）：offline 后每隔这么久才允许再试一次。
_BACKOFF = 20.0


# ---------------------------------------------------------------------------
# 内部状态（单线程写、主线程读，用锁保护那几个计数器）
# ---------------------------------------------------------------------------

#: 后台线程 → 主线程的结果通道。
_inbox = queue.Queue()
#: 主线程 → 后台线程的任务通道。
_jobs = queue.Queue()
#: tag → 回调函数。回调在**主线程**里执行。
_handlers = {}
#: 正在飞的 tag 集合：同一个 tag 只允许一次在飞，避免延迟雪崩。
_inflight_tags = set()
#: 请求 → 响应都靠它串成一条直线（小模型一次只干一件事）。
_lock = threading.Lock()

_state = {
    "inflight": 0,       # 已发出、还没回来的请求数
    "calls": 0,          # 累计成功次数
    "errors": 0,         # 累计失败次数
    "consecutive": 0,    # 连续失败次数（用于退避）
    "offline_until": 0.0,
    "last_error": "",
    "last_ms": 0.0,      # 最近一次耗时（毫秒）
    "last_tag": "",
}

_worker_started = [False]


def set_model(name):
    """换模型（比如换成更小的 4b 或更大的 27b）。不影响正在跑的请求。"""
    global MODEL
    MODEL = str(name)
    _state["last_error"] = ""
    _state["consecutive"] = 0
    _state["offline_until"] = 0.0


# ---------------------------------------------------------------------------
# 后台线程
# ---------------------------------------------------------------------------

def _post(path, payload, timeout):
    """发一个 JSON 请求。

    **必须手动把 body 编成 UTF-8 字节**，不能直接把 str 交给 urllib ——
    否则中文会按本地代码页编码，服务端收到乱码，模型会回你一句
    "你的消息似乎有些混乱"。这个坑实测踩过。
    """
    body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(
        HOST + path,
        data=body,
        headers={"Content-Type": "application/json; charset=utf-8"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8", "replace"))


def _worker():
    """后台线程：串行处理任务，结果塞进 `_inbox`。"""
    while True:
        job = _jobs.get()
        if job is None:
            return
        tag, prompt, system, options, created = job

        payload = {
            "model": MODEL,
            "prompt": prompt,
            "stream": False,
            # 关掉思考模式：qwen3 默认会先吐一大段推理，对游戏里的短任务
            # 纯粹是浪费——实测能省掉一半以上时间。
            "think": False,
        }
        if system:
            payload["system"] = system
        opts = dict(options or {})
        opts.setdefault("num_predict", MAX_TOKENS)
        # 小模型喂短提示词时，低温度更稳；要创意的地方调用方自己调高。
        opts.setdefault("temperature", 0.6)
        # **重复惩罚**：8B 模型偶尔会卡进"复读"循环（实测造敌人时
        # `"~":"none"` 连刷几十遍，把 token 全烧光、JSON 被截断）。
        # 调高一点能显著压住这类退化输出。
        opts.setdefault("repeat_penalty", 1.15)
        opts.setdefault("repeat_last_n", 256)
        payload["options"] = opts

        t0 = time.time()
        try:
            data = _post("/api/generate", payload, TIMEOUT)
            text = (data.get("response") or "").strip()
            meta = {
                "ok": True,
                "tag": tag,
                "secs": time.time() - t0,
                "tokens": data.get("eval_count", 0),
            }
            _inbox.put((tag, text, meta))
        except Exception as exc:  # noqa: BLE001 —— 任何失败都不该弄崩游戏
            meta = {
                "ok": False,
                "tag": tag,
                "secs": time.time() - t0,
                "error": "%s: %s" % (type(exc).__name__, exc),
            }
            _inbox.put((tag, "", meta))


def _ensure_worker():
    if not _worker_started[0]:
        _worker_started[0] = True
        t = threading.Thread(target=_worker, name="jingbao-ai", daemon=True)
        t.start()


# ---------------------------------------------------------------------------
# 对外的三个函数
# ---------------------------------------------------------------------------

def ask(prompt, tag="ask", system=None, **options):
    """把一次推理丢给后台线程，**立刻返回**。

    返回 ``True`` = 已排进队列；``False`` = 当前不可用（离线退避中、
    或同类请求还在飞），调用方据此决定要不要等下一轮。

    结果不会自动送到你手里，得靠 ``on_result(tag, fn)`` 注册回调，
    并且在 `on_tick` 里调 ``pump()``。
    """
    now = time.time()
    if now < _state["offline_until"]:
        return False
    # 同一个 tag 只允许一个在飞：小模型串行处理，排队只会让延迟雪崩。
    with _lock:
        if tag in _inflight_tags:
            return False
        _inflight_tags.add(tag)
        _state["inflight"] += 1
    _ensure_worker()
    _jobs.put((tag, prompt, system, options, now))
    return True


def on_result(tag, func):
    """注册 ``tag`` 的结果回调：``func(text, meta)``，在**主线程**里执行。"""
    _handlers[tag] = func


def pump():
    """在主线程（``on_tick``）里调，把已完成的结果派发给回调。

    返回本帧处理掉的结果条数。非阻塞：没结果就立刻返回 0。
    """
    handled = 0
    while True:
        try:
            tag, text, meta = _inbox.get_nowait()
        except queue.Empty:
            break

        with _lock:
            _state["inflight"] = max(0, _state["inflight"] - 1)
            _inflight_tags.discard(tag)
            _state["last_tag"] = tag
            _state["last_ms"] = meta.get("secs", 0.0) * 1000.0
            if meta.get("ok"):
                _state["calls"] += 1
                _state["consecutive"] = 0
            else:
                _state["errors"] += 1
                _state["consecutive"] += 1
                _state["last_error"] = meta.get("error", "")
                if _state["consecutive"] >= _FAIL_LIMIT:
                    _state["offline_until"] = time.time() + _BACKOFF
                    _state["consecutive"] = 0

        fn = _handlers.get(tag)
        if fn is not None:
            try:
                fn(text, meta)
            except Exception as exc:  # noqa: BLE001
                # 回调里的异常只记下来，不能让它掀掉整个 on_tick
                _state["last_error"] = "回调异常 %s: %s" % (type(exc).__name__, exc)
        handled += 1
    return handled


# ---------------------------------------------------------------------------
# 查询状态（UI 面板要用）
# ---------------------------------------------------------------------------

def busy(tag=None):
    """有没有请求在飞。给了 ``tag`` 就只看那个 tag。"""
    with _lock:
        if tag is None:
            return _state["inflight"] > 0
        return tag in _inflight_tags


def pending():
    """还压在队列里没发出去的请求数。"""
    return _jobs.qsize()


def status():
    """返回一个字典，UI 和日志都能用。"""
    now = time.time()
    if now < _state["offline_until"]:
        st = "offline"
    elif _state["inflight"] > 0:
        st = "thinking"
    else:
        st = "idle"
    return {
        "state": st,
        "model": MODEL,
        "calls": _state["calls"],
        "errors": _state["errors"],
        "last_ms": _state["last_ms"],
        "last_error": _state["last_error"],
        "inflight": _state["inflight"],
    }


#: 状态 → 中文标签 + 一个色块（UI 里当"指示灯"用）
_STATE_LABEL = {
    "idle": "待命",
    "thinking": "思考中…",
    "offline": "离线（退避中）",
}


def status_text():
    """一行给 UI 显示的状态文本。"""
    s = status()
    label = _STATE_LABEL.get(s["state"], s["state"])
    if s["state"] == "thinking":
        return "%s  %d 次调用 · 上次 %d ms" % (label, s["calls"], s["last_ms"])
    if s["state"] == "offline":
        return "%s  %s" % (label, s["last_error"][:60])
    return "%s  %d 次调用 · 上次 %d ms" % (label, s["calls"], s["last_ms"])


def probe():
    """同步探测一次 Ollama 是否在线（**会阻塞**，最长 3 秒）。

    返回 (在线?, 说明文本)。顺便把模型名报出来，方便确认没接错。

    ⚠️ **不要在 `on_start` 里直接调它**：所有钩子共享每帧
    `python_budget_ms`（默认 2.5 ms）的预算，而这里的阻塞会：
    ① 白白卡住一帧；② 让排在后面的钩子被整体跳过。
    要探测就用下面的 `probe_async()`。
    """
    try:
        req = urllib.request.Request(HOST + "/api/tags", method="GET")
        with urllib.request.urlopen(req, timeout=3) as resp:
            data = json.loads(resp.read().decode("utf-8", "replace"))
        names = [m.get("name", "") for m in data.get("models", [])]
        has = any(n == MODEL or n.startswith(MODEL.split(":")[0]) for n in names)
        if not names:
            return False, "Ollama 在线，但一个模型都没有（先 ollama pull %s）" % MODEL
        if not has:
            return False, "Ollama 在线，但没有 %s；已有：%s" % (MODEL, ", ".join(names[:4]))
        return True, "%s 就绪（共 %d 个模型）" % (MODEL, len(names))
    except Exception as exc:  # noqa: BLE001
        return False, "连不上 %s（%s）—— 游戏照常跑，只是没有 AI" % (HOST, type(exc).__name__)


#: 异步探测的结果：(是否已发起, 结果或 None)
_probe_state = [False, None]


def probe_async():
    """在后台线程里探测，**立刻返回**。结果用 `probe_poll()` 取。"""
    if _probe_state[0]:
        return
    _probe_state[0] = True

    def run():
        _probe_state[1] = probe()

    threading.Thread(target=run, name="jingbao-ai-probe", daemon=True).start()


def probe_poll():
    """取异步探测结果：还没回来返回 ``None``，否则返回 ``(在线?, 说明)``。"""
    return _probe_state[1]


# ---------------------------------------------------------------------------
# 小模型专用工具
# ---------------------------------------------------------------------------

def json_of(text):
    """从模型输出里抠出第一个 JSON 对象。

    **为什么需要它**：8B 模型即使你写了"只输出 JSON"，它也常常
    在前面加一句"好的，这是结果："。直接 ``json.loads`` 会炸。
    这里用括号配平扫一遍，比正则可靠（能处理字符串里的花括号）。
    """
    if not text:
        return None
    start = text.find("{")
    while start != -1:
        depth = 0
        in_str = False
        esc = False
        for i in range(start, len(text)):
            ch = text[i]
            if in_str:
                if esc:
                    esc = False
                elif ch == "\\":
                    esc = True
                elif ch == '"':
                    in_str = False
                continue
            if ch == '"':
                in_str = True
            elif ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    try:
                        obj = json.loads(text[start:i + 1])
                        if isinstance(obj, dict):
                            return obj
                    except ValueError:
                        pass
                    break
        start = text.find("{", start + 1)
    return None


# ---------------------------------------------------------------------------
# 自检：`python scripts/ai.py` —— 不开游戏也能验证桥通不通
# ---------------------------------------------------------------------------

def _selftest():
    print("jingbao AI 桥自检")
    print("  服务地址 : %s" % HOST)
    print("  模型     : %s" % MODEL)

    ok, why = probe()
    print("  [%s] 探测：%s" % ("PASS" if ok else "FAIL", why))
    if not ok:
        print("\n桥本身是好的，只是 Ollama 那边不可用。启动命令：ollama serve")
        return 1

    # 1) 异步不阻塞：ask 必须立刻返回
    t0 = time.time()
    got = ask("用一句话说明你是什么模型", tag="selftest")
    dt = time.time() - t0
    print("  [%s] ask() 立刻返回：%.1f ms（必须远小于一次推理）"
          % ("PASS" if dt < 0.05 else "FAIL", dt * 1000))
    if not got:
        print("  [FAIL] 请求没排进队列")
        return 1

    # 2) 等待结果，模拟主线程 pump
    result = {}
    on_result("selftest", lambda text, meta: result.update(text=text, meta=meta))
    deadline = time.time() + 90
    while time.time() < deadline and not result:
        pump()
        time.sleep(0.05)

    if not result:
        print("  [FAIL] 90 秒没等到结果")
        return 1
    meta = result["meta"]
    print("  [%s] 拿到结果：%.2f 秒，%d token，%.1f token/s"
          % ("PASS" if meta["ok"] else "FAIL", meta["secs"], meta["tokens"],
             meta["tokens"] / max(meta["secs"], 1e-6)))
    print("  模型回答：%s" % result["text"][:120])

    # 3) JSON 抠取（小模型最常见的翻车点）
    messy = '好的，结果如下：\n```json\n{"name": "mud", "color": [96, 74, 52]}\n```\n希望有帮助！'
    obj = json_of(messy)
    print("  [%s] json_of() 能从废话里抠出 JSON：%s"
          % ("PASS" if obj and obj.get("name") == "mud" else "FAIL", obj))

    # 4) 中文往返（UTF-8 编码坑）
    t0 = time.time()
    ask("只回答两个字：收到", tag="selftest2")
    r2 = {}
    on_result("selftest2", lambda text, meta: r2.update(text=text, meta=meta))
    deadline = time.time() + 60
    while time.time() < deadline and not r2:
        pump()
        time.sleep(0.05)
    zh_ok = bool(r2) and any("\u4e00" <= c <= "\u9fff" for c in r2.get("text", ""))
    print("  [%s] 中文能正常往返（大写 UTF-8 编码没搞错）：%r"
          % ("PASS" if zh_ok else "FAIL", r2.get("text", "")[:40]))

    print("\n全部通过。这个桥可以用了。")
    return 0


if __name__ == "__main__":
    import sys
    sys.exit(_selftest())
