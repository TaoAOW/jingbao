//! 元素（材质）定义表。
//!
//! 这一层是 **Rust 侧的「编译产物」**：Python 脚本写完元素后，最终落到这里的
//! [`MaterialDef`] 上。热循环只认 `MaterialId`（u16 索引），不碰 Python 对象，
//! 所以模拟速度与「元素是用什么语言定义的」无关。

use std::collections::HashMap;

pub type MaterialId = u16;

/// 保留 id：真空 / 空气。id 0 永远是它，任何地方写 0 就等于「擦除」。
pub const ID_VOID: MaterialId = 0;
pub const NAME_VOID: &str = "air";

/// 物态。决定该元素走哪条内置运动规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatterState {
    /// 真空 / 空气：不参与模拟，只作为「可被占据」的空间。
    Empty,
    /// 固体：永远不动（只能被反应或笔刷改变）。
    Solid,
    /// 粉末：会下落、会成堆，有休止角。
    Powder,
    /// 液体：下落 + 横向铺平 + 按密度分层。
    Liquid,
    /// 气体：上升 + 横向漂散。
    Gas,
}

impl Default for MatterState {
    fn default() -> Self {
        MatterState::Solid
    }
}

impl MatterState {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "empty" | "air" | "void" | "none" => MatterState::Empty,
            "powder" | "granular" | "sand" | "dust" => MatterState::Powder,
            "liquid" | "fluid" | "water" | "molten" => MatterState::Liquid,
            "gas" | "vapor" | "vapour" | "smoke" | "fume" => MatterState::Gas,
            "solid" | "static" | "wall" | "rock" => MatterState::Solid,
            _ => MatterState::Solid,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            MatterState::Empty => "empty",
            MatterState::Solid => "solid",
            MatterState::Powder => "powder",
            MatterState::Liquid => "liquid",
            MatterState::Gas => "gas",
        }
    }

    /// 会不会主动移动。真空和固体都是「不动」的，但它们不动的理由不同：
    /// 真空是因为它是空位，固体是因为它是墙。
    #[inline(always)]
    pub fn is_movable(self) -> bool {
        matches!(self, MatterState::Powder | MatterState::Liquid | MatterState::Gas)
    }
}

/// 单个元素的完整定义。
///
/// 字段语义见 `docs/架构原理与用法.md` 的「元素参数表」。这里只强调一点：
/// **凡是能声明成数据的，就不要写成代码**——声明式参数走 Rust 快路径，
/// 只有真正例外的逻辑才落回 Python 回调。
#[derive(Debug, Clone)]
#[allow(dead_code)] // 这些字段是刻意暴露给脚本读的属性，Rust 内核本身未必用到
pub struct MaterialDef {
    pub id: MaterialId,
    pub name: String,

    // ---- 外观 ----
    /// 基础 RGB。
    pub color: [u8; 3],
    /// 每格随机明暗抖动幅度（0..255），模仿 Noita 的颗粒质感。
    pub color_variance: u8,

    // ---- 物态与运动 ----
    pub state: MatterState,
    /// 密度，单位随意（kg/m³ 量级最直观）。只用于比较大小。
    pub density: f32,
    /// 每 tick 最多下落几格。
    pub fall_speed: u8,
    /// 每 tick 尝试移动的概率（1.0 = 每次都动，越小越「黏」）。
    pub move_chance: f32,
    /// 粉末被挡住时斜向滑落的概率，0 = 堆成尖锥，1 = 完全流平。
    pub slide: f32,
    /// 液体每 tick 最大横向铺开格数。
    pub dispersion: u8,

    // ---- 寿命 / 燃烧 ----
    /// 自然寿命（tick）；0 表示永生。归零后变成 `lifetime_into`。
    pub lifetime: u16,
    /// 寿命耗尽后变成什么（名字，加载后解析成 id）。
    pub lifetime_into: String,
    pub lifetime_into_id: MaterialId,
    /// 可燃度 0..1。供 Python 反应规则读取（Rust 不内置燃烧）。
    pub flammability: f32,

    // ---- 其它属性（留给脚本反应使用）----
    /// 耐酸性 0..1，1 = 完全免疫。
    pub acid_resist: f32,
    /// 硬度 0..1，供挖掘类逻辑使用。
    pub hardness: f32,
    /// 是否导电。
    pub conductive: bool,
    /// 自发光强度 0..1（当前仅作为数据保留，渲染层暂未启用辉光）。
    pub glow: f32,
    /// 自由标签，脚本里可用 `w.has_tag(name, "hot")` 查询。
    pub tags: Vec<String>,

    // ---- Python 行为钩子 ----
    /// 该元素是否注册了 Python 行为回调。
    pub has_behavior: bool,
    /// 行为回调每多少 tick 触发一次（默认 1 = 每 tick）。
    pub behavior_interval: u32,
}

impl Default for MaterialDef {
    fn default() -> Self {
        Self {
            id: ID_VOID,
            name: String::new(),
            color: [255, 0, 255], // 洋红 = 未定义颜色，方便一眼看出来
            color_variance: 0,
            state: MatterState::Solid,
            density: 1000.0,
            fall_speed: 1,
            move_chance: 1.0,
            slide: 0.6,
            dispersion: 0,
            lifetime: 0,
            lifetime_into: String::new(),
            lifetime_into_id: ID_VOID,
            flammability: 0.0,
            acid_resist: 0.0,
            hardness: 0.5,
            conductive: false,
            glow: 0.0,
            tags: Vec::new(),
            has_behavior: false,
            behavior_interval: 1,
        }
    }
}

impl MaterialDef {
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// 元素注册表：`Vec` 做 id → 定义，`HashMap` 做名字 → id。
///
/// id 就是下标，热循环里 `defs[id as usize]` 是一次数组索引，没有哈希开销。
#[derive(Debug, Default, Clone)]
pub struct MaterialRegistry {
    defs: Vec<MaterialDef>,
    by_name: HashMap<String, MaterialId>,
}

impl MaterialRegistry {
    /// 建一个只含「真空 / 空气」的空表。
    pub fn new() -> Self {
        let mut reg = Self {
            defs: Vec::with_capacity(64),
            by_name: HashMap::new(),
        };
        let void = MaterialDef {
            id: ID_VOID,
            name: NAME_VOID.to_string(),
            color: [0, 0, 0],
            color_variance: 0,
            state: MatterState::Empty,
            density: 1.0,
            tags: vec!["air".into(), "empty".into()],
            ..Default::default()
        };
        reg.defs.push(void);
        reg.by_name.insert(NAME_VOID.to_string(), ID_VOID);
        reg.by_name.insert("empty".to_string(), ID_VOID);
        reg.by_name.insert("void".to_string(), ID_VOID);
        reg
    }

    /// 注册一个元素。重名会直接覆盖旧定义（保留原 id），这样热重载时
    /// 场景里的粒子不会因为 id 变化而全部错位。
    pub fn insert(&mut self, mut def: MaterialDef) -> MaterialId {
        if let Some(&existing) = self.by_name.get(&def.name) {
            def.id = existing;
            self.defs[existing as usize] = def;
            return existing;
        }
        let id = self.defs.len() as MaterialId;
        def.id = id;
        self.by_name.insert(def.name.clone(), id);
        self.defs.push(def);
        id
    }

    pub fn id(&self, name: &str) -> Option<MaterialId> {
        self.by_name.get(name).copied()
    }

    /// 名字 → id，找不到就退回真空。
    pub fn id_or_void(&self, name: &str) -> MaterialId {
        self.id(name).unwrap_or(ID_VOID)
    }

    pub fn name(&self, id: MaterialId) -> &str {
        self.defs
            .get(id as usize)
            .map(|d| d.name.as_str())
            .unwrap_or(NAME_VOID)
    }

    #[inline(always)]
    pub fn get(&self, id: MaterialId) -> &MaterialDef {
        // id 只可能来自本表，越界说明是内部 bug；退回真空比 panic 温和
        self.defs.get(id as usize).unwrap_or(&self.defs[0])
    }

    #[inline(always)]
    pub fn defs(&self) -> &[MaterialDef] {
        &self.defs
    }

    /// 可变访问某个定义（脚本宿主给元素打「有行为回调」标记时用）。
    pub fn def_mut(&mut self, id: MaterialId) -> Option<&mut MaterialDef> {
        self.defs.get_mut(id as usize)
    }

    /// 全部可变访问。
    #[allow(dead_code)]
    pub fn defs_mut(&mut self) -> &mut [MaterialDef] {
        &mut self.defs
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn names(&self) -> Vec<String> {
        self.defs.iter().map(|d| d.name.clone()).collect()
    }

    /// 把所有「指向别的元素」的字符串字段解析成 id。
    ///
    /// 必须在**所有**元素都注册完之后调用一次，否则脚本里可以正序引用
    /// 尚未定义的元素（Noita 的 lua 也是这样两阶段解析的）。
    pub fn resolve_references(&mut self) {
        let mut resolved: Vec<(usize, MaterialId)> = Vec::new();
        for (i, def) in self.defs.iter().enumerate() {
            if def.lifetime_into.is_empty() {
                resolved.push((i, ID_VOID));
            } else {
                let id = self.by_name.get(&def.lifetime_into).copied().unwrap_or(ID_VOID);
                resolved.push((i, id));
            }
        }
        for (i, id) in resolved {
            self.defs[i].lifetime_into_id = id;
        }
    }

    /// 重载脚本后，把旧注册表里的 id 映射到新注册表。
    ///
    /// 返回 `old_id -> new_id` 的查找表；找不到同名元素就映射到真空
    /// （也就是那些元素在场景里消失，而不是变成别的怪东西）。
    pub fn remap_from(&self, old: &MaterialRegistry) -> Vec<MaterialId> {
        let mut map = vec![ID_VOID; old.len()];
        for (i, def) in old.defs.iter().enumerate() {
            map[i] = self.id(&def.name).unwrap_or(ID_VOID);
        }
        map
    }
}
