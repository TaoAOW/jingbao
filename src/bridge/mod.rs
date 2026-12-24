//! 织桥（阶段 A）：折水成桥。
//!
//! 这是任务书 `docs/晶胞-织桥开发任务书.md` 的实现。按职责切成七块，
//! **依赖方向是单向的**（越靠上越不知道世界）：
//!
//! ```text
//!   math    整数仿射 + 拱形修正          不认识井、角色、UI
//!   wire    四邻投票 + 时钟             认识「线」，不认识桥
//!   lab     账本 + 一次请求如何结算      认识格子与活体，不认识 Bevy
//!   scene   铺地形 + 网格适配器          认识 Grid，不认识时钟
//!   overlay 覆盖层标记                   认识像素缓冲，不认识规则
//!   run     Bevy 侧：输入 / 子步 / HUD   把上面几块接起来
//!   report  无窗口验收（只算，不比）      不读期望答案
//! ```
//!
//! 规则只有一份：**数学在 `math`，结算在 `lab`，计时在 `wire`**。
//! `run` 里不许出现桥的坐标常量，`lab` 里不许出现 Bevy 类型。

mod art;
pub mod editor;
pub mod hud;
pub mod lab;
pub mod math;
pub mod overlay;
pub mod report;
pub mod run;
pub mod scene;
pub mod studio;
pub mod tour;
pub mod wire;

pub use run::{LabMode, LabRes};
