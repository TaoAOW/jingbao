# 晶胞 ASCII 音频规范 v1

> **这是给「以后要动这套东西的人 / 智能体」看的。**
>
> 本项目的所有声音都**不是 wav 文件**，而是 `scripts/sounds/*.txt` 里的文本记谱。
> 这份文档是整个转换链路的权威定义：格式语法、语义规则、合成管线、数据布局、
> 对外契约、以及**怎样把它整个换掉而不动内核**。
>
> 权威实现只有一处：`scripts/chiptune.py`。本文与它必须保持一致；
> 一旦不一致，以本文为准、去改实现。

---

## 0. 一句话

```
scripts/sounds/boom.txt    ←  纯文本，里面是音符
        │  chiptune.py 解析 + 合成 + 打包
        ▼
   WAV 字节（RIFF 头 + 16 位 PCM）
        │  jingbao.define_sound(name, wav, duration)
        ▼
   Rust: Audio { clips: Vec<SoundClip> }
        │  AudioSource { bytes: Arc<[u8]> }
        ▼
   Bevy: AudioPlayer + PlaybackSettings
        │  rodio 0.22 → cpal → WASAPI
        ▼
   声卡
```

**关键分工**：解析、音高换算、波形生成、包络、混音**全部只在 Python 侧发生**。
Rust 只认识「一段合法的 WAV 字节」。所以换格式（文本 → MIDI → 程序生成 →
真 wav 文件）、换语言、换合成器，都**不需要改一行 Rust**。

---

## 1. 为什么不用 wav 文件

| | wav | ASCII 文本 |
|---|---|---|
| 用眼睛看 | 得开音频软件 | 任何编辑器直接看 |
| 改一个音 | 重录 | 改一个字母 |
| git diff | 二进制，看不出改了什么 | 逐行可见，能 review |
| 调「音调高一点」 | 要重新合成 | 把 `C4` 改成 `E4` |
| 体积 | 8 秒 44.1kHz 单声道 = 700 KB | 同样内容约 300 字节 |
| 依赖 | 需要音频库 | 只用 Python 标准库 |

文本记谱的代价是音色简单——方波 / 脉冲 / 三角 / 锯齿 / 噪声那一档，
也就是 FC / GB 时代的音色。对像素游戏来说，这恰恰是对的味道。

---

## 2. 文件位置与命名

```
scripts/sounds/<名字>.txt
```

* 目录固定是 `scripts/sounds/`（`chiptune.DEFAULT_SOUND_DIR`）。
* `<名字>` 就是脚本里 `sound("<名字>")` 和 `play("<名字>")` 用的名字。
* 编码 UTF-8，允许带 BOM（会自动剥掉）。
* 扩展名必须是 `.txt`。**这些文件不会被脚本加载器当成脚本执行**
  （它只扫 `.py`），它们是被 `chiptune.py` 主动读取的**数据文件**。

---

## 3. 语法（严格定义）

先把每行的**行首空白剥掉**再判断类型。全文只有三种行：

```
注释    : "#" 开头，但不是 "###"
分节    : "###" <空白> <类型> [<空白> <名字>]
数据    : 其余非空行，属于当前分节
```

### 3.1 分节类型

| 分节 | 写法 | 作用 |
|---|---|---|
| 元信息 | `### meta` | 整首曲子的参数 |
| 音轨 | `### track <名字>` | 一条音轨 |

未知的分节类型 → **报错**（不是忽略），并给出文件名与行号。

### 3.2 meta 节

```
<键> = <值> [任意注释文字]
```

| 键 | 类型 | 默认 | 含义 |
|---|---|---|---|
| `bpm` | 数字 | `120` | 每分钟拍数 |
| `steps` | 整数 | `8` | 每拍分几格（4 = 十六分音符，8 = 三十二分音符） |
| `sample_rate` | 整数 | `44100` | 采样率（4000 ~ 192000） |
| `volume` | 数字 | `1.0` | 总音量 |
| `title` | 文本 | 空 | 只给日志看的名字 |

**meta 可以整个省略** —— 所有键都有默认值。

### 3.3 track 节

```
<键> = <值> [任意注释文字]
```

| 键 | 类型 | 默认 | 含义 |
|---|---|---|---|
| `notes` | 音符序列 | 空 | 这条音轨弹什么（见 3.4） |
| `wave` | 枚举 | `square` | 波形，见下表 |
| `volume` | 数字 | `0.6` | 这条音轨的音量 |
| `attack` | 数字 | `0.004` | 起音时长（秒）：从 0 线性升到峰值 |
| `decay` | 数字 | `0.30` | 衰减时长（秒）：从峰值线性降到 0 |
| `duty` | 数字 | `0.5` | **仅 `pulse`**：占空比 0~1 |
| `detune` | 数字 | `0` | 音分偏差。同一条旋律叠两层不同 detune 会明显变厚 |
| `pan` | — | — | 预留（v1 单声道，接受但忽略） |

波形：

| 名字 | 音色 | 典型用途 |
|---|---|---|
| `sine` | 纯正弦，最柔和 | 低音、提示音 |
| `square` | 方波（占空比固定 0.5） | 主旋律，经典 8-bit |
| `pulse` | 可变占空比脉冲 | 主旋律（`duty=0.25` 更「薄」更亮） |
| `saw` | 锯齿，最亮最刺 | 强调、尾音 |
| `triangle` | 三角，介于正弦和方波之间 | 低音、跳跃音 |
| `noise` | 确定性白噪声 | 打击乐、爆炸、嘶嘶声 |

### 3.4 notes 的语法

音符用空白分隔，`|` 是**纯排版符号**（按小节对齐用，解析时丢掉）：

| 写法 | 含义 |
|---|---|
| `C4` `A3` `F#5` | 音名 + 八度。`A4` = 440 Hz，`C4` = 中央 C |
| `C#4` `Db4` | 升号 / 降号（`b` 小写）。两者等价 |
| `.` | **休止符**：这一格静音，同时重置相位 |
| `-` | **延音**：继续上一个音（包络也接着算，见 4.2） |
| `\|` | 分隔符，忽略 |

音名可用：`C C# D D# E F F# G G# A A# B`，也接受降号写法
（`Db Eb Gb Ab Bb`）以及 `Cb` / `B#` 这两个跨八度的写法。

八度可以写负数（`C-1` 是最低音）。

### 3.5 完整例子

```
# scripts/sounds/jump.txt

### meta
bpm = 300
steps = 4
sample_rate = 44100

### track boing
wave = triangle
volume = 0.55
attack = 0.002
decay = 0.16
notes = C4 - | G4 - | - .

### track click
wave = noise
volume = 0.10
attack = 0.001
decay = 0.03
notes = C4 . | . . | . .
```

### 3.6 完整 BNF

```bnf
file        ::= line*
line        ::= comment | section | payload
comment     ::= WS* "#" ( !"##" any )*
section     ::= WS* "###" WS+ kind ( WS+ name )? WS*
kind        ::= "meta" | "track"
payload     ::= WS* assignment
assignment  ::= key WS* "=" WS* token ( WS+ anything )?

notes       ::= note*
note        ::= pitch | "." | "-" | "|"
pitch       ::= [A-Ga-g] ("#" | "b")? "-"? digit+
```

值只取「等号右边第一个空白分隔的 token」，**后面的内容一律忽略**，
所以注释不需要任何语法：

```
decay = 0.18        # 短促
```

---

## 4. 语义规则

### 4.1 时间轴

```
每格时长 = 60 / bpm / steps           （秒）
每格样本 = round(每格时长 × sample_rate)
总长     = max(各音轨 notes 长度) × 每格样本
```

音轨长度可以不一样，短的后面自动算静音。**总时长由最长的音轨决定。**

### 4.2 包络（这一条最容易做错）

包络是**按整颗音符**算的，不是按格算的：

```
音符从第 start 个样本开始
age  = 当前样本序号 - start
if age < attack_samples:  env = age / attack_samples
else:                     env = max(0, 1 - (age - attack_samples) / decay_samples)
```

于是 `-` 延音是**真的把音符拉长并继续衰减**。
如果每格都重新起音，`C4 - - -` 听起来会变成「哒哒哒哒」四个短音而不是一个长音
—— 这是实现时踩过的坑，见第 11 节。

### 4.3 相位

相位按**样本**累加（`phase += 频率 / 采样率`），不是按格重置。
遇到新音符或休止符时相位归零（听感更「脆」）。

### 4.4 混音

```
1. 所有音轨逐样本相加
2. 乘以 total_volume / 音轨数      ← 按轨数归一化，避免叠轨爆音
3. 硬限幅到 [-1, 1]
4. 转 16 位有符号小端整数（× 32767）
```

### 4.5 确定性

噪声用自带的 xorshift（种子固定），所以**同一份文本每次合成的字节完全一致**。
自检因此可以直接逐字节比对，不需要容差。

---

## 5. 数据布局（逐字节）

### 5.1 PCM

* 单声道（v1 恒为 1）
* 16 位有符号整数，**小端**
* 长度 = 帧数 × 声道数 × 2

第 `i` 个样本 = `pcm[2i] | (pcm[2i+1] << 8)`，取值 -32768 ~ 32767。

### 5.2 WAV 容器

标准 44 字节 RIFF 头 + PCM，由 Python 标准库的 `wave` 模块生成：

| 偏移 | 长度 | 内容 |
|---|---|---|
| 0 | 4 | `RIFF` |
| 4 | 4 | 文件长度 - 8 |
| 8 | 4 | `WAVE` |
| 12 | 4 | `fmt ` |
| 16 | 4 | 16（fmt 块长度） |
| 20 | 2 | 1（PCM） |
| 22 | 2 | 声道数 |
| 24 | 4 | 采样率 |
| 28 | 4 | 字节率 |
| 32 | 2 | 块对齐 |
| 34 | 2 | 位深（16） |
| 36 | 4 | `data` |
| 40 | 4 | PCM 字节数 |
| 44 | … | PCM |

因为格式固定，`data` 长度必须**正好等于** `wav.len() - 44` ——
自检就是靠这条抓出「头写错了」的。

---

## 6. 对外契约（换实现时必须保持不变的部分）

```python
chiptune.load(name, path=None, directory=None, register=True, force=False) -> Clip
```

| 字段 | 类型 | 约束 |
|---|---|---|
| `Clip.name` | `str` | 音效名 |
| `Clip.sample_rate` | `int` | 采样率，4000 ~ 192000 |
| `Clip.channels` | `int` | 声道数（v1 恒为 1） |
| `Clip.pcm` | `bytes` | 16 位小端 PCM，长度 = 帧数 × 声道数 × 2 |
| `Clip.duration` | `float` | 时长（秒），必须与 `pcm` 长度自洽 |
| `Clip.wav` | `bytes` | **完整 WAV 文件字节**（RIFF 头 + PCM） |

辅助（不参与契约，但实现里用得到）：

* `chiptune.parse(text, filename) -> Tune` —— **纯函数**，只做语法解析。
* `chiptune.render(tune, name) -> Clip` —— **纯函数**，只做合成。
* `chiptune.note_to_freq("A4") -> 440.0` —— 音名换算。
* `chiptune._preview(clip)` —— 把峰值包络画成 ASCII，肉眼验证用。

**只要 `load()` 返回满足上表的 `Clip`，整个合成实现就可以随意重写。**

`register=False` 时完全不碰 `jingbao`，于是它能在**没有引擎**的情况下单独调用
—— 这正是 `python scripts/chiptune.py` 能跑的原因。

---

## 7. 内核侧接口

Rust 侧接收端只有一个函数（`src/script/bindings.rs`）：

```python
jingbao.define_sound(name: str, wav: bytes, duration: float) -> None
```

内核据此做的事：

1. 校验 `len(wav) >= 44`；
2. 校验前 12 字节是 `RIFF....WAVE`；
3. 存成 `audio::SoundClip { name, wav: Arc<[u8]>, duration }`。

然后 `src/audio/render.rs` 把它包成 Bevy 的资源：

```rust
AudioSource { bytes: Arc<[u8]> }      // Bevy 的音频资源就是这个形状
```

**它不关心字节从哪来、怎么合成的。** 真 wav 文件、程序生成、甚至手工构造，
只要能通过上面两条校验就能用。

> **为什么不需要自定义 Decode、不需要碰 rodio/cpal 的 API？**
> 因为 `AudioSource` 只是「一段音频文件字节」，**解码发生在播放时**。
> 所以「内存里生成音频」这条路在 Bevy 里是免费的。

播放侧（`jingbao` + `World`）：

| 接口 | 说明 |
|---|---|
| `Audio::play(name, volume, speed, looping) -> Option<u64>` | 入队一次播放，返回**播放编号** |
| `Audio::stop(voice)` | 停掉某一次播放（循环的背景音乐靠它收场） |
| `AudioSource` + `PlaybackSettings::DESPAWN` | 每次播放 spawn 一个实体，播完自销毁 |
| `PlaybackSettings::LOOP` | 循环播放 |

每次播放都是**独立的实体**，所以同一个音效天然可以叠加。

---

## 8. 怎样替换实现（返工清单）

想换成 MIDI、换成程序生成、换成读真 wav/ogg、换成别的语言写的合成器，
按这个清单走：

1. **保持 `load()` 的输入输出契约不变**（第 6 节）。这是唯一的硬约束。
2. **保持 `jingbao.define_sound(name, wav, duration)` 的调用方式不变**（第 7 节）。
   如果你换掉整个 Python 层，就自己调这个函数。
3. **`scripts/engine.py` 的 `sound()` / `play()` / `stop()` 不用改** ——
   它们只依赖 `Clip` 的字段和 `define_sound`。
4. **内核一行都不用改。** 包括音频播放、热重载、实体音效。
5. **跑第 9 节的三个验证**，全绿才算返工完成。

需要特别小心、最容易在重写时丢掉的语义：

* **包络按整颗音符算，不是按格算** —— 否则延音会变成一串短音（第 11 节坑 2）。
* **`Clip.wav` 必须是合法的 44 字节头 WAV** —— 内核只认它，
  其它字段是给脚本和自检用的。
* **噪声必须确定性** —— 否则自检没法逐字节比对，也没法复现 bug。

---

## 9. 验证方法

### 9.1 合成器自身的自检（不需要引擎、不需要声卡）

```cmd
python scripts/chiptune.py
```

覆盖：解析、音高换算、合成、WAV 头、确定性（两次合成逐字节一致）、报错定位。

### 9.2 肉眼看波形

```cmd
python scripts/chiptune.py jump            :: 打印这一段的 ASCII 峰值包络
python scripts/chiptune.py boom out.wav    :: 顺便导出 wav，可以用任意播放器听
```

`_preview()` 画的是**峰值包络并按其自身峰值归一化**，所以形状看得清楚。
如果按满幅归一化，一个正常音效会画成一整块实心矩形，什么也看不出来。

### 9.3 引擎侧端到端

```cmd
cargo run -- --selftest
```

其中**场景 8** 专门盯这条链路，逐条校验每个音效的 WAV 头：

| 断言 | 抓什么问题 |
|---|---|
| 音效已注册 | 脚本没加载 / 路径错 |
| 每个音效都是合法的 44.1kHz / 16bit / 单声道 WAV，且时长自洽 | 头写错、采样率错、`data` 长度和总长对不上 |
| 背景音乐比 UI 提示音长得多 | 时长算错（比如每格样本数算反） |
| play 返回播放编号 / 队列里正好 1 条 / 循环也走同一条路 | 播放队列没接上 |
| stop 能停掉循环播放 | 停止通道没接上 |
| 播放不存在的音效返回 `None` | 静默失败（最难查的一类） |

### 9.4 实机

```cmd
cargo run
```

* 启动后应该听到背景音乐循环（`[音效] 已注册 5 个音效…`）；
* 按 `M` 开关音乐、`J` 跳跃音、`K` 爆炸音、`L` 嘶嘶声；
* 史莱姆起跳时会响「啵」（脚本读实体状态触发的，带限流）；
* 点 UI 的「试听爆炸 / 试听嘶嘶声」也能出声。

---

## 10. 报错样例（这些消息是故意做成能直接定位的）

```
chiptune.SoundError: scripts/sounds/boom.txt:12:
  看不懂的音符 'Q9'
       合法写法：C4 / C#4 / Db4 / . （休止） / - （延音） / | （分隔，忽略）
```

```
chiptune.SoundError: scripts/sounds/boom.txt:8: 未知波形 'wav'
  （可用：sine / square / pulse / saw / triangle / noise）
```

```
chiptune.SoundError: scripts/sounds/boom.txt:5: 数据行出现在任何 '###' 分节之前：'C4 . E4'
       记谱要先写 '### meta' 或 '### track <名字>'
```

```
chiptune.SoundError: 找不到音效文件：scripts/sounds/hit.txt
       ASCII 记谱应放在 scripts/sounds/<名字>.txt
```

```
RuntimeError: 资产声明（define_element / define_sheet / define_mob / define_sound /
  define_panel）只能在**脚本加载期**调用，也就是写在模块顶层。
  钩子（on_start / ...）里已经不再收资产了 —— 那里应该用 play() / ui.set() / w.spawn()。
```

---

## 11. 踩过的坑（改实现前必读）

1. **`-` 延音最初每格重启包络。**
   结果是 `C4 - - -` 听起来像四声短促的「哒哒哒哒」，而不是一个长音。
   原因：包络按「格内样本序号」算，每格都从 0 开始。
   修法：记住音符的**起始样本号**，用「从起点算的年龄」决定包络。
   **这是最容易再犯的一条。**

2. **降号音名的换算多减了一次半音，而且 `Cb` 会差一个八度。**
   最初写成「取 `letter+"B"` 的半音数再减 1」——但表里 `DB = 1` 已经是 Db 的半音数，
   再减 1 就变成 C 了。`Cb4` 更麻烦：它其实是低八度的 `B3`，按 `12*(octave+1)+11`
   会算成 `B4`。修法：降号直接查表，再对 `Cb` / `B#` 这两个跨八度的情况特判。

3. **预览图按满幅 32767 归一化。**
   任何正常音效都会被画成一整块实心矩形，等于没有信息。
   修法：按这一段的**最高峰值**归一化。

4. **`sound()` 写在 `on_start` 里会报「不在加载状态」。**
   资产声明（音效 / 图集 / 元素 / UI 面板）只能在**模块顶层**执行；
   钩子里只能用 `play()` / `stop()`。这不是限制，是刻意的分工：
   加载期收资产、运行期用资产。

5. **ICU4X 的日志曾经绕过一切日志框架。**
   和音频无关，但它把音频的启动日志一起淹了，所以也记在这里：
   `icu_provider` 的 `logging` feature 关闭时会把日志宏 shim 成
   `std::eprintln!`，`RUST_LOG` 和 Bevy 的 `LogPlugin` 都管不着。
   详见 `docs/架构原理与用法.md` 的「静默失效」一节。

---

## 12. 以后可以扩展的方向

v1 刻意没做，但接口已经留好的：

* **立体声 / pan**：`Clip.channels` 字段已经在契约里了，
  `pan` 键也已经在解析器里被接受（当前忽略）。把合成改成双声道即可。
* **滑音（portamento）**：`notes` 里加 `C4~E4` 之类的语法，
  在 4.3 的相位推进里按样本插值频率。
* **琶音 / 和弦简写**：`C4+E4+G4` 展开成三条相位。
* **每帧时长表**：让某些音符更长，而不是所有格等长。
* **ADSR**：现在是线性 attack + 线性 decay，加 sustain / release 很容易。
* **PCM 采样播放**：读真 wav 当音色，和合成音轨混在一起。
* **鼓机**：`noise` + 极短 decay 已经是 hi-hat 了；
  再加个「按音高过滤噪声」就是底鼓/军鼓。

> 无论怎么扩，**请保留 `.txt` 这条路径**。它是这个项目「声音可以 diff、
> 可以手写、可以在宿舍里改一个字母就换一个音」的核心卖点。
