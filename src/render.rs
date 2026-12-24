//! 渲染层：把网格逐格刷进一张纹理，再用一个 [`Sprite`] 铺满视野；
//! HUD 用屏幕空间的 UI 文本单独画。
//!
//! 这一层薄得出奇，因为「像素风沙盘」根本不需要网格体、材质和光照——
//! 每帧一次 CPU 写显存就够了。400×225 的网格是 9 万格，
//! 每帧 36 万字节，对显存带宽来说不值一提。

use bevy::asset::RenderAssetUsages;
use bevy::camera::{ClearColorConfig, ScalingMode};
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::PrimaryWindow;

use crate::engine::{Grid, MaterialDef, MatterState, SharedWorld, ID_VOID};
use crate::light::LightField;
use crate::look::Look;
use crate::script::Scripts;

/// 标记铺满视野的那张网格纹理。
#[derive(Component)]
pub struct GridSprite;

/// 标记「世界相机」。
///
/// **必须存在**：加了 UI 相机之后场景里有两台相机，
/// 所有 `cameras.single()` 都会失败 —— 输入系统（画笔/施法）会直接 return，
/// 表现就是「完全不能画、也放不出法术」，而且不报错。
/// 输入/拾取相关的查询都只认这个标记。
#[derive(Component)]
pub struct WorldCamera;

/// 标记 HUD 文本节点。
#[derive(Component)]
pub struct HudText;

/// UI 用的中文字体。
///
/// **为什么要单独加载字体**：Bevy 内置的默认字体（`FiraMono-subset`）只有
/// 拉丁字形，中文会渲染成空白方块。所以 HUD、脚本面板、以后任何 UI 文本
/// 都必须显式指定一个带 CJK 字形的字体。
///
/// 这里用的是 `assets/fonts/NotoSansSC-VF.ttf`（Noto Sans SC，**SIL OFL 许可**，
/// 可以随程序自由分发）。想换字体只要改这一行 ——
/// `assets/` 就是 Bevy `AssetServer` 的根目录。
#[derive(Resource)]
pub struct UiFont(pub Handle<Font>);

/// 在一切 UI 之前把字体挂上。加载是异步的，头几帧中文可能还没出来，正常。
pub fn load_font(mut commands: Commands, assets: Res<AssetServer>) {
    let handle: Handle<Font> = assets.load("fonts/NotoSansSC-VF.ttf");
    commands.insert_resource(UiFont(handle));
}

/// 统一的 `TextFont` 构造，免得每处都重复写字体句柄。
pub fn font_at(size: f32, ui_font: &UiFont) -> TextFont {
    TextFont {
        font: ui_font.0.clone().into(),
        font_size: FontSize::Px(size),
        ..default()
    }
}

/// 关掉自动换行的 `TextLayout`。
///
/// **这不是可有可无的优化，是必须的。** Bevy 默认的 `LineBreak::WordBoundary`
/// 会为 CJK 文本去查断行位置，而精简构建（`default-features = false`）没有把
/// ICU4X 那套中文分词模型打进来，结果**每帧、每段文本**都往 stderr 打一条
/// `ICU4X data error: No segmentation model for complex script: Chinese/Japanese`。
/// 实测开着默认换行跑十几秒能刷到 **8 万多条**，日志彻底没法看。
///
/// 关掉自动换行之后就不会去问分词器了。我们的 HUD 和面板本来也不需要自动换行
/// （定宽单行，真要换行直接写 `\n`）。
pub fn no_wrap() -> TextLayout {
    TextLayout {
        linebreak: LineBreak::NoWrap,
        ..default()
    }
}

/// 网格纹理句柄 + 当前尺寸（尺寸变了要重建纹理）。
///
/// **注意这里的 `w`/`h` 是「视野」大小，不是世界大小。**
/// 世界可以很大（现在 3200×640），但纹理只覆盖相机看得见的那一块 ——
/// 见 `Viewport` 的说明。
#[derive(Resource)]
pub struct GridTexture {
    pixels_per_cell: usize,
    pub handle: Handle<Image>,
    pub w: usize,
    pub h: usize,
}

/// 每格占多少屏幕像素（逻辑像素）。这是 1 倍缩放下的基准值。
pub const CELL_PX: f32 = 3.0;

/// **视野：相机的唯一事实来源。**
///
/// # 为什么要有这个东西
///
/// 一开始的做法是「把整个世界刷成一张纹理，再缩放到窗口里」。世界只有
/// 400×225 时这没问题，但它有个天然上限：世界一大，要么纹理爆掉，
/// 要么缩到看不清（3200 格宽塞进 1200 像素 = 每格 0.375 像素）。
///
/// 现在改成**只刷看得见的那一块**：纹理永远是视野大小（约 400×225），
/// 与世界尺寸无关。于是 3200×640 和 400×225 的开销完全一样。
///
/// # 为什么相机不自己记位置
///
/// 相机跟随、方向键平移、缩放三个功能都需要知道「现在看的是哪一块」。
/// 如果让相机的 `Transform` 当权威，另外两处就得反过来读它、再反算回格坐标，
/// 一来一回就会出现「跟随和手动平移互相打架」——本项目在「同一个事实两个来源」
/// 上已经栽过好几次（`UiOpen`、元素下标），所以这里定死：
///
/// > **`Viewport` 说了算，相机的 `Transform` / `Projection` 只是它的投影。**
///
/// 每帧由 [`update_viewport`] 单向写进相机，没有任何一处反向写回来。
#[derive(Resource, Clone, Copy, Debug)]
pub struct Viewport {
    /// 视野左上角在网格里的坐标（格）。
    ///
    /// **用浮点。** 格是整数，但镜头不能按整格跳 —— 一格 = 3 像素，
    /// 整格步进的跟随看起来就是一路抖。取整只发生在刷纹理那一步
    /// （`upload_grid` 里 `round()`），那是渲染细节，不影响这里是唯一来源。
    pub x: f32,
    pub y: f32,
    /// 视野多大（格）。
    pub w: usize,
    pub h: usize,
    /// 缩放倍率：>1 = 拉近（格子变大、看到更少）。
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 400,
            h: 225,
            zoom: 1.0,
        }
    }
}

impl Viewport {
    /// 按窗口尺寸和缩放倍率，算出视野应该有多少格。
    ///
    /// 多算 2 格余量：小数格 + 窗口边框会导致边缘露出一条背景色，
    /// 多刷两格就不会看到那条缝。
    pub fn fit(&mut self, win: Vec2, gw: usize, gh: usize) {
        let cell = (CELL_PX / self.zoom).max(0.25);
        self.w = ((win.x / cell).ceil() as usize + 2).clamp(16, gw.max(16));
        self.h = ((win.y / cell).ceil() as usize + 2).clamp(16, gh.max(16));
    }

    /// 视野中心在网格坐标里的位置。
    pub fn center(&self) -> Vec2 {
        Vec2::new(self.x + self.w as f32 * 0.5, self.y + self.h as f32 * 0.5)
    }

    /// 把视野夹在世界范围内。世界比视野还小的时候，贴左上角。
    pub fn clamp_to(&mut self, gw: usize, gh: usize) {
        let mx = (gw as f32 - self.w as f32).max(0.0);
        let my = (gh as f32 - self.h as f32).max(0.0);
        self.x = self.x.clamp(0.0, mx);
        self.y = self.y.clamp(0.0, my);
    }

    /// 把视野中心移到网格坐标 `(cx, cy)`。
    pub fn center_on(&mut self, cx: f32, cy: f32) {
        self.x = cx - self.w as f32 * 0.5;
        self.y = cy - self.h as f32 * 0.5;
    }
}

/// 相机平移用的键。
///
/// 提成常量是为了能被自检断言：方向键专供相机，绘制/工具键不许占用它们。
pub const CAMERA_PAN_KEYS: [KeyCode; 4] = [
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
];

/// 每帧推进视野：缩放 → 尺寸 → 方向键平移 → 夹回世界 → 写进相机。
///
/// **必须在 `upload_grid` 之前跑**：上传要用的正是这一帧算出来的视野矩形。
pub fn update_viewport(
    world: Res<SharedWorld>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut view: ResMut<Viewport>,
    mut cam: Query<(&mut Transform, &mut Projection), With<Camera2d>>,
    lab: Res<crate::bridge::LabMode>,
) {
    // 练习场：取景是**整关一屏**，钉死在世界矩形上，不跟随、不缩放。
    //
    // 为什么不复用一路跟随：这一关的整个内容就是一张 160×96 的图，玩家需要
    // 同时看见两口井、桥面和时钟环（任务书 1：「角色在左岸，镜头能看到两个
    // 水井、桥区和会发光的时钟环」）。跟随镜头会把其中一样推到画外。
    if lab.on {
        return;
    }
    let (gw, gh, hero, shake) = {
        let g = world.lock();
        // 镜头跟随的目标：**第一个活着的主角精灵**。
        //
        // 为什么不做成一个 `Focus` 资源、让脚本写进去：那会多出一份「镜头跟谁」
        // 的事实来源，而脚本随时可能把主角删掉/重生，资源里的坐标就会指向
        // 一个不存在的东西。直接在要用的时候按类型名取一次，永远不会过期。
        //
        // 没有主角（自检、纯沙盘）时 `hero` 是 None，整段跟随逻辑不执行，
        // 方向键平移和以前完全一样 —— 所以这个改动不会影响任何既有行为。
        // 只跟**活着**的主角：重生的实现是「新建一个实例」，旧的那只还留在
        // `insts` 里（dead）。取 `ids_of().first()` 会一直跟着尸体，
        // 表现成「镜头停在死亡地点、玩家在屏幕边上」——踩过。
        let hero = g
            .sprites
            .ids_of("hero")
            .iter()
            .filter_map(|&id| g.sprites.get(id))
            .find(|s| s.alive)
            .map(|s| (s.x, s.y));
        (g.grid.w, g.grid.h, hero, g.sprites.shake)
    };

    let win = windows
        .single()
        .map(|w| Vec2::new(w.width(), w.height()))
        .unwrap_or(Vec2::new(1200.0, 675.0));

    // --- 缩放 ---
    // 用 `just_pressed` 离散步进，而不是 `pressed` 连续缩：
    // 视野尺寸一变就要重建纹理，按住键连续缩等于每帧重新分配一块 360 KB。
    if keys.just_pressed(KeyCode::Equal) {
        view.zoom = (view.zoom * 1.25).clamp(0.25, 8.0);
    }
    if keys.just_pressed(KeyCode::Minus) {
        view.zoom = (view.zoom / 1.25).clamp(0.25, 8.0);
    }

    view.fit(win, gw, gh);

    // --- 方向键手动平移 ---
    // 速度按「视野宽度的 0.9 倍每秒」，所以放大之后平移也会自动变慢，
    // 不会出现「拉近之后一按方向键就飞过去」。
    let mut dx = 0.0f32;
    let mut dy = 0.0f32;
    if keys.pressed(CAMERA_PAN_KEYS[0]) {
        dx -= 1.0;
    }
    if keys.pressed(CAMERA_PAN_KEYS[1]) {
        dx += 1.0;
    }
    if keys.pressed(CAMERA_PAN_KEYS[2]) {
        dy -= 1.0;
    }
    if keys.pressed(CAMERA_PAN_KEYS[3]) {
        dy += 1.0;
    }
    if dx != 0.0 || dy != 0.0 {
        let step = view.w as f32 * 0.9 * time.delta_secs();
        view.x += dx * step;
        view.y += dy * step;
    }

    // --- 镜头跟随主角 ---
    //
    // 只有「存在主角」且「本帧没按方向键」时才跟：手动平移永远优先，
    // 松手之后镜头再慢慢追上主角。用指数插值而不是直接吸附，
    // 是因为整格步进的镜头会在 3 px/格 下抖得很难看（`Viewport` 的文档里
    // 说过同一件事：相机不能按整格跳）。
    if let Some((hx, hy)) = hero {
        if dx == 0.0 && dy == 0.0 {
            let tx = hx - view.w as f32 * 0.5;
            let ty = hy - view.h as f32 * 0.5;
            let k = (1.0 - (-10.0 * time.delta_secs()).exp()).clamp(0.0, 1.0);
            view.x += (tx - view.x) * k;
            view.y += (ty - view.y) * k;
        }
    }

    // --- R：镜头复位 ---
    if keys.just_pressed(KeyCode::KeyR) {
        view.zoom = 1.0;
        view.fit(win, gw, gh);
        view.center_on(gw as f32 * 0.5, gh as f32 * 0.5);
    }

    view.clamp_to(gw, gh);

    // --- 单向写进相机 ---
    let c = view.center();
    for (mut tf, mut proj) in &mut cam {
        // 屏幕抖动：命中时 `sprites.shake` 置值，按帧衰减。
        // 两个不同频率的正弦相乘，看起来像随机抖而不是机械摆动。
        let t = time.elapsed_secs() as f32;
        let jx = (t * 91.0).sin() * (t * 37.0).cos() * shake * 0.22;
        let jy = (t * 137.0).cos() * (t * 53.0).sin() * shake * 0.22;
        tf.translation = Vec3::new(c.x + jx, -(c.y + jy), 1000.0);
        if let Projection::Orthographic(o) = &mut *proj {
            // `Fixed` 而不是 `AutoMin`：这里要的就是「一格 = 固定几像素」，
            // 视野装不下整个世界才对 —— 装得下就说明做法退回去了。
            o.scaling_mode = ScalingMode::Fixed {
                width: view.w as f32,
                height: view.h as f32,
            };
            o.scale = 1.0;
        }
    }
}

fn make_image(w: usize, h: usize) -> Image {
    let mut img = Image::new_fill(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[16, 16, 22, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    // 最近邻采样：像素必须硬边，不能糊
    img.sampler = ImageSampler::nearest();
    img
}

/// 启动：建网格贴图、建相机、建 HUD。
///
/// 坐标约定（整个项目都遵守这一条）：
/// **世界坐标 = 网格坐标**，格 `(x, y)` 的中心在 `(x + 0.5, -(y + 0.5))`。
/// 于是左上角格 (0,0) 落在原点附近，鼠标换算不需要任何偏移量。
///
/// 注意这里的**纹理只有视野那么大**，不是整个世界。细节见 [`Viewport`]。
pub fn setup_render(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    world: Res<SharedWorld>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut view: ResMut<Viewport>,
    ui_font: Res<UiFont>,
    lab: Res<crate::bridge::LabMode>,
) {
    let (gw, gh) = {
        let g = world.lock();
        (g.grid.w, g.grid.h)
    };
    let win = windows
        .single()
        .map(|w| Vec2::new(w.width(), w.height()))
        .unwrap_or(Vec2::new(1200.0, 675.0));
    view.fit(win, gw, gh);
    // 启动时先对准世界中心；之后由 `update_viewport` 按方向键平移 / 缩放维护。
    view.center_on(gw as f32 * 0.5, gh as f32 * 0.5);
    view.clamp_to(gw, gh);

    // 练习场单独取景。相机仍用世界格，纹理为每格 8×8 像素。
    let scale = if lab.on {
        let (x, y) = crate::bridge::lab::DEFAULT_ORIGIN;
        view.w = 64;
        view.h = 42;
        view.x = (x - 25) as f32;
        view.y = (y - 20) as f32;
        view.zoom = 1.;
        crate::bridge::overlay::SCALE
    } else {
        1
    };
    let handle = images.add(make_image(view.w * scale, view.h * scale));

    let c = view.center();
    commands.spawn((
        Sprite {
            image: handle.clone(),
            custom_size: Some(Vec2::new(view.w as f32, view.h as f32)),
            ..default()
        },
        Transform::from_xyz(c.x, -c.y, 0.0),
        GridSprite,
    ));

    // 相机：`Fixed` = 「视野矩形正好是这么多世界单位」。
    //
    // 之前用的是 `AutoMin { min_width: w, min_height: h }`，也就是「至少看到
    // 整个世界」—— 那是在「世界 = 一屏」的前提下才成立的。现在世界有 3200 格宽，
    // 那样做等于把整个世界压进一屏（每格 0.375 像素）。
    let scaling = if lab.on {
        ScalingMode::AutoMin {
            min_width: view.w as f32,
            min_height: view.h as f32,
        }
    } else {
        ScalingMode::Fixed {
            width: view.w as f32,
            height: view.h as f32,
        }
    };
    commands.spawn((
        Camera2d,
        WorldCamera,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: scaling,
            ..OrthographicProjection::default_2d()
        }),
        Transform::from_xyz(c.x, -c.y, 1000.0),
        Camera {
            order: 0,
            ..default()
        },
    ));

    // UI 相机：**必须单独一台**。
    //
    // 世界相机用的是 `Fixed` 投影（视野 = view.w×view.h 世界单位），
    // Bevy 的 UI 拾取会拿这台相机做「屏幕 → UI」的坐标换算；
    // 用 Fixed 投影换算出来的位置和面板实际画的位置对不上 ——
    // 表现就是「面板看得见、鼠标点不动、悬停也不亮」，而且不报错。
    // UI 相机用默认的 `WindowSize` 投影，拾取和排版才在同一个坐标系里。
    commands.spawn((
        Camera2d,
        IsDefaultUiCamera,
        Camera {
            order: 1,
            clear_color: ClearColorConfig::None,
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::WindowSize,
            ..OrthographicProjection::default_2d()
        }),
        Transform::from_xyz(0.0, 0.0, 2000.0),
    ));

    if lab.on {
        commands.insert_resource(GridTexture {
            handle,
            w: view.w,
            h: view.h,
            pixels_per_cell: scale,
        });
        return;
    }
    // HUD 用 UI 而非 Text2d。
    //
    // 原因是 `Text2d` 的字号是**世界单位**，会跟着相机缩放一起被放大；
    // 想要屏幕上 12px 的字，世界字号就得小到 4px 左右，光栅化出来再放大
    // 三倍必然糊。UI 文本直接按屏幕像素排版，多大就是多大。
    //
    // 字体必须显式指定成带 CJK 字形的那一个，否则中文是空白方块。
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(8.0),
            left: Val::Px(8.0),
            padding: UiRect::all(Val::Px(7.0)),
            ..default()
        },
        Text::new(""),
        font_at(12.5, &ui_font),
        no_wrap(),
        TextColor(Color::srgb(0.82, 0.88, 0.94)),
        BackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.68)),
        HudText,
    ));

    commands.insert_resource(GridTexture {
        pixels_per_cell: scale,
        handle,
        w: view.w,
        h: view.h,
    });
}

/// 光照缓冲（半分辨率，跨帧复用）。
///
/// # 为什么不再「原地加邻居颜色」
///
/// 旧实现是：每个发光格把颜色按 12 个固定权重加到周围 2 格的像素上。
/// 这等于**对光做无序求和**：一格岩浆池有一千多个发光格，每个格子都往
/// 邻格加一次，池子中间被加了上百次 —— 结果就是整片过曝成白斑，看不出形状。
///
/// 现在改成真正的「先积累、再模糊、最后叠加」：
///
/// 1. 把每个发光格的颜色 × 强度写进一张**半分辨率**的光照图；
/// 2. 做一次可分离的 5 抽头模糊（权重 1-2-3-2-1），得到柔和衰减；
/// 3. 双线性放大回全分辨率，用 screen 混合叠到底色上（永远不会爆白）。
///
/// 模糊是**归一化**的，所以密集的发光区得到的是「平均亮度」而不是「求和」——
/// 一片水晶不会烧成白块，单个水晶也还有一小圈柔光。
/// 半分辨率是为了把每帧成本压在 1 ms 以内（全分辨率要 4 倍）。
#[derive(Resource, Default)]
pub struct GlowBuf {
    a: Vec<f32>,
    b: Vec<f32>,
    // 半分辨率下逐行记录模糊可能影响的区间，右端不包含在内。
    horizontal: Vec<std::ops::Range<usize>>,
    vertical: Vec<std::ops::Range<usize>>,
    surface: Vec<i32>,
}

/// 当前生效的外观（`scripts/palette/look.txt` 里 `active` 指的那一套）。
/// 作为资源而不是塞进 `World`：它只影响画面，不参与模拟，
/// 换外观不该让 `SharedWorld` 的锁范围和生命周期跟着变。
/// 热重载（`F5`）时由 `main::hot_reload` 替换。
#[derive(Resource, Clone)]
pub struct LookRes(pub Look);

impl Default for LookRes {
    fn default() -> Self {
        Self(Look::default())
    }
}

/// 光照缓冲（视野大小，跨帧复用）。
///
/// 包一层资源是为了让它跟着 Bevy 的 `ResMut` 走；真正的算法在
/// [`crate::light::LightField`]。**静止的世界里它是零成本的**：
/// 只有视野移动或地形被改过才会重算。
#[derive(Resource, Default)]
pub struct LightBuf(pub LightField);

impl GlowBuf {
    fn ensure(&mut self, w: usize, h: usize) {
        let len = w * h * 3;
        self.a.resize(len, 0.0);
        self.b.resize(len, 0.0);
        self.a.fill(0.0);
        self.b.fill(0.0);
        self.horizontal.resize(h, w..0);
        self.horizontal.fill(w..0);
        self.vertical.resize(h, w..0);
        self.vertical.fill(w..0);
    }

    /// 与底色同一遍收集光源，不再为寻找光源重扫整屏。
    fn emit(&mut self, x: usize, y: usize, width: usize, def: &MaterialDef) {
        let span = &mut self.horizontal[y];
        span.start = span.start.min(x.saturating_sub(2));
        span.end = span.end.max((x + 3).min(width));
        let o = (y * width + x) * 3;
        for c in 0..3 {
            let v = def.color[c] as f32;
            self.a[o + c] += (v + (255.0 - v) * 0.35) * def.glow;
        }
    }
}

/// 每帧把**视野里的那一块**网格刷进纹理。
///
/// 只遍历 `view.w × view.h` 格，与世界大小无关 —— 所以 3200×640 的世界
/// 和 400×225 的世界在这里的开销一模一样。
pub fn upload_grid(
    world: Res<SharedWorld>,
    view: Res<Viewport>,
    vfx: Res<crate::vfx::Vfx>,
    time: Res<Time>,
    look: Res<LookRes>,
    mut glow: ResMut<GlowBuf>,
    mut light: ResMut<LightBuf>,
    mut tex: ResMut<GridTexture>,
    mut images: ResMut<Assets<Image>>,
    mut sprite_q: Query<(&mut Sprite, &mut Transform), With<GridSprite>>,
    lab: Res<crate::bridge::LabRes>,
) {
    // 持锁范围尽量小：整个上传过程只做一次加锁
    let guard = world.lock();
    let grid = &guard.grid;
    let defs = guard.mats.defs();

    // 视野大小变了（窗口缩放 / 改 zoom / 热重载换了世界）→ 重建纹理。
    //
    // 这里**不看世界尺寸**：世界大小和纹理大小已经解耦了，
    // 世界变大不需要重建纹理，只需要每帧刷别的区域。
    if tex.w != view.w || tex.h != view.h {
        let old = tex.handle.clone();
        let scale = tex.pixels_per_cell;
        tex.handle = images.add(make_image(view.w * scale, view.h * scale));
        images.remove(&old);
        tex.w = view.w;
        tex.h = view.h;
        for (mut sprite, _) in &mut sprite_q {
            sprite.image = tex.handle.clone();
            sprite.custom_size = Some(Vec2::new(view.w as f32, view.h as f32));
        }
    }

    let Some(mut image) = images.get_mut(&tex.handle) else {
        return;
    };
    let Some(data) = image.data.as_mut() else {
        return;
    };
    if data.len() < view.w * view.h * 4 {
        return;
    }

    if tex.pixels_per_cell > 1 {
        crate::bridge::overlay::draw(data, &view, &lab, grid, &guard.sprites, time.elapsed_secs());
        return;
    }

    // 第一层：格子（颜色 + 辉光）。抽成独立函数，因为无头预览
    // （`--vfx-sheet`）要用**同一份**代码 —— 预览和游戏长得不一样是最坏的调试体验。
    paint_cells(
        grid,
        defs,
        &look.0,
        &view,
        data,
        &mut glow,
        &mut light.0,
        time.elapsed_secs(),
        view.y.round() as i32,
    );

    // 第二层：粒子（精灵层）。颜色叠在格子上，光最后加，所以热的东西会「亮出来」。
    vfx.draw(data, &view);

    // 第三层：精灵（有状态的物体）。压在最上面，因为它们要挡在粒子前面。
    guard.sprites.draw(data, &view);

    // 第四层：法术特效（火球 / 天雷 / 雪崩）。加色混合，压在所有东西上面。
    guard.spells.draw(data, &view);

    // 精灵跟着视野走：中心 = 视野中心（世界坐标里 y 轴向下，所以要取负）
    let c = view.center();
    for (_, mut tf) in &mut sprite_q {
        tf.translation = Vec3::new(c.x, -c.y, 0.0);
    }
}

/// 把视野里的格子画进 RGBA 缓冲：底色 + 颗粒 + 边缘阴影 + 光照。
///
/// **为什么从 `upload_grid` 里抽出来**：无头预览要复用完全相同的像素。
/// 只要这份代码有两份拷贝，预览和游戏就会慢慢长歪，而「预览好看、游戏难看」
/// 这种 bug 是肉眼最难查的。
///
/// 一格的画法分成**两段**，这条分界线是这一层最重要的约定：
///
/// 1. **算明暗**（`lum`）：接触阴影、深度衰减、岩层斑驳 —— 全是客观量，
///    不掺任何「配色决定」，每一条的口径都能在 `look` 里调强度；
/// 2. **明暗 → 颜色**：只做一件事，`look.light(lum)` 查表得到「光」，
///    乘上材质固有色。**整个画面的颜色只由这一处决定**，所以换气质
///    永远只需改 `scripts/palette/look.txt`。
///
/// `data` 必须是 `view.w * view.h * 4`，布局 RGBA8。
pub fn paint_cells(
    grid: &Grid,
    defs: &[MaterialDef],
    look: &Look,
    view: &Viewport,
    data: &mut [u8],
    glow: &mut GlowBuf,
    light: &mut LightField,
    time: f32,
    world_top: i32,
) {
    // 视野位置是浮点（镜头要平滑），取整只发生在**这里** ——
    // 纹理是按整格切的，多取的半格由 `fit()` 里的 +2 余量兜住。
    let ox = view.x.round() as i32;
    let oy = view.y.round() as i32;
    let gw = grid.w as i32;
    let gh = grid.h as i32;

    // 光：视野变了 / 地形动过才重算，静止的时候这一句什么都不做。
    light.sync(grid, defs, look, ox, oy, view.w, view.h);

    // ------------------------------------------------------------------
    // 第一遍：底色 + 颗粒 + 接触阴影
    // ------------------------------------------------------------------
    //
    // 接触阴影（AO）：固体格子每挨着一个空气格，就压暗 7%。
    // 没有它，石头和黑色空腔的交界是一条硬边，看起来像剪纸；
    // 有了它，洞口和石块的轮廓会自己「陷」下去。
    const BG: [u8; 4] = [20, 22, 30, 255];

    // 每列的地表高度（从世界顶往下第一格非空气）。
    //
    // 用途只有一个：决定一格空气是「天空」还是「洞穴」。
    // 现在天空和洞穴都是同一个近黑背景，地表那条线就永远只是一条突兀的横边；
    // 有天光之后，洞口会有方向感，玩家也能一眼看出自己在地表还是地下。
    // 只扫视野内的列（世界 3200 列时也就几百列），一帧几十万次读取，可以忽略。
    let lw = view.w.div_ceil(2);
    let lh = view.h.div_ceil(2);
    glow.surface.resize(view.w, gh);
    glow.surface.fill(gh);
    let mut has_glow = false;
    for (vx, surf) in glow.surface.iter_mut().enumerate() {
        let gx = ox + vx as i32;
        if gx < 0 || gx >= gw {
            continue;
        }
        for y in 0..gh {
            if grid.cells[y as usize * grid.w + gx as usize] != ID_VOID {
                *surf = y;
                break;
            }
        }
    }

    for vy in 0..view.h {
        let gy = oy + vy as i32;
        let row_ok = gy >= 0 && gy < gh;
        let g_row = gy.max(0) as usize * grid.w;
        let depth = look.depth_shade((world_top + vy as i32) as f32);
        for vx in 0..view.w {
            let o = (vy * view.w + vx) * 4;
            let gx = ox + vx as i32;
            if !row_ok || gx < 0 || gx >= gw {
                data[o..o + 4].copy_from_slice(&BG);
                continue;
            }
            let i = g_row + gx as usize;
            let id = grid.cells[i] as usize;

            // 空气：地表以上画天光（越靠近地平线越亮），以下画洞穴。
            // 两个颜色 + 曲线都在 look 里（sky_top / sky_horizon / sky_curve）。
            if id == ID_VOID as usize {
                let sy = glow.surface[vx];
                if gy < sy {
                    let k = gy as f32 / (sy.max(1)) as f32;
                    let c = look.sky(k);
                    // 天空是背景板：它不会因为前面立了根柱子就变黑，
                    // 所以只用 `sky_shadow` 这个很轻的比例受光调制。
                    // 影子主要靠「地面取上方空气的光」体现（见 LightField 的补光）。
                    let g = look.sky_shadow + (1.0 - look.sky_shadow) * light.lit(vx, vy);
                    data[o..o + 4].copy_from_slice(&[
                        (c[0] as f32 * g) as u8,
                        (c[1] as f32 * g) as u8,
                        (c[2] as f32 * g) as u8,
                        255,
                    ]);
                } else {
                    // 洞穴里的空气：**光沿着洞道传进来多少，这里就亮多少**。
                    // 以前这里是一个固定底色，所以洞穴内部是一片死黑，
                    // 看不出「洞有多深、开口在哪个方向」。
                    let g = look.ambient + (1.0 - look.ambient) * light.lit(vx, vy);
                    let c = look.cave;
                    data[o..o + 4].copy_from_slice(&[
                        (c[0] as f32 * g) as u8,
                        (c[1] as f32 * g) as u8,
                        (c[2] as f32 * g) as u8,
                        255,
                    ]);
                }
                continue;
            }

            let def = match defs.get(id) {
                Some(d) => d,
                None => {
                    data[o..o + 4].copy_from_slice(&BG);
                    continue;
                }
            };
            // 明暗系数：1.0 = 无遮挡的受光面。下面每一步都是在它上面减 / 乘，
            // 而且全是客观量 —— 真正的颜色要到最后的 `look.light()` 才出现。
            //
            // 边缘压暗：只对「固体」做。液体/气体挨着空气是正常的（水面、火苗），
            // 给它们也压暗会让水面的高光变脏。
            if def.glow > 0.0 {
                if !has_glow {
                    glow.ensure(lw, lh);
                    has_glow = true;
                }
                glow.emit(vx / 2, vy / 2, lw, def);
            }
            let mut lum = 1.0f32;
            // 全局光照：光沿洞道传进来多少，这一格就亮多少；
            // 完全照不到的地方只留 `ambient` 这点环境光（0 = 纯黑）。
            // 固体的值在 LightField 里已经算好了（优先取正上方那一格的光）——
            // 这里对固体和对空气用的是**同一个查表**，不需要再分叉。
            let lit = light.lit(vx, vy);
            lum *= look.ambient + (1.0 - look.ambient) * lit;
            if def.state == MatterState::Solid && def.id != ID_VOID {
                let air_at = |dx: i32, dy: i32| -> bool {
                    let (nx, ny) = (gx + dx, gy + dy);
                    nx < 0
                        || ny < 0
                        || nx >= gw
                        || ny >= gh
                        || grid.cells[ny as usize * grid.w + nx as usize] == ID_VOID
                };
                let (up, down) = (air_at(0, -1), air_at(0, 1));
                let (left, right) = (air_at(-1, 0), air_at(1, 0));
                let air = up as i32 + down as i32 + left as i32 + right as i32;
                lum -= look.ao * air as f32;

                // ---- 朝向 ----
                //
                // 光从天上来：朝上的面是受光面，朝下的面是自遮挡面。
                // 没有这一条，一堆石头只有「挨着空气 = 一起变暗」的均匀描边，
                // 看起来是一张平贴的剪影；有了它，每一格都会根据地形的凹凸
                // 自己亮或暗，石堆第一次「凸」了出来。
                //
                // 这是雨世界那张朝向图的元胞版：它靠手标 RGB 记每个面的朝向，
                // 我们不需要标 —— 四个邻居是不是空气，就是朝向。
                if up {
                    lum += look.rim_up;
                }
                if down {
                    lum += look.rim_down;
                }
                lum += look.rim_side * (left as i32 + right as i32) as f32;
            }
            // 液体要「流」，火要「跳」：静态噪声再好看也是一张照片。
            // 用一个很便宜的二维正弦行波给液体/火焰加时间维度 ——
            // 每格 1~2 次三角函数，只对液体和燃烧的格子算，开销可忽略。
            let anim = match def.state {
                MatterState::Liquid => {
                    let f = (gx as f32 * 0.33 + time * 1.5).sin()
                        * (gy as f32 * 0.21 - time * 0.8).cos();
                    f * 26.0
                }
                MatterState::Gas if def.has_tag("burning") => {
                    let f = (gx as f32 * 1.9 + gy as f32 * 2.3 + time * 14.0).sin();
                    f * 14.0
                }
                _ => 0.0,
            };
            // 深度明暗：越往地下越暗。
            //
            // 这是给「洞穴」这件东西补的一层空气透视：没有它，地表和 400 格深的
            // 地狱是一样亮的，整个画面像一张平铺的贴图；有了它，往下走会自然变暗，
            // 视线也会被推向亮处（洞口、水面、岩浆）。
            // 用世界坐标而不是屏幕坐标，所以镜头上下平移时明暗不会跟着跑。
            // 从哪一行开始压、压多快、压到几成，全部在 look 里（见 `depth_shade`）。
            lum *= depth;

            // 大尺度斑驳：用 2 格和 6 格两种粒度的噪声给固体加「岩层 / 苔痕」。
            //
            // 只有逐格噪声的话，石头就是一整块均匀的灰 + 一片细沙；
            // 有了 6 格粒度的明暗，才看得出「这块岩层偏暗、那块偏亮」，
            // 3 像素一格的放大下，这是让大面石头不显得像塑料的最便宜的办法。
            if def.state == MatterState::Solid {
                let ix = gx as usize;
                let iy = gy as usize;
                let c6 = grid.noise[(iy / 6) * grid.w + ix / 6] as f32;
                let c2 = grid.noise[(iy / 2) * grid.w + ix / 2] as f32;
                lum *= 1.0 + (c6 * 0.0011 + c2 * 0.00055) * look.mottle;
            }

            let variance = def.color_variance as f32;
            let grain = if variance == 0.0 {
                anim
            } else {
                // 噪点先做一次 2×2 加权平均（4-2-2-1），再吃进颜色。
                //
                // 逐像素独立噪声在「一格 = 3 屏幕像素」的放大下就是电视雪花：
                // 远看是一片脏灰，近看全是噪点，什么形状都读不出来。
                // 平均之后仍然有颗粒感，但读起来是「石材的斑驳」而不是静电。
                // 权重偏向自己（4），是为了保留一点逐格的方向感，不至于糊成一片。
                let left = if gx > 0 { i - 1 } else { i };
                let up = if gy > 0 { i - grid.w } else { i };
                let upleft = if gx > 0 && gy > 0 { i - grid.w - 1 } else { i };
                let n = grid.noise[i] as f32 * 4.0
                    + grid.noise[left] as f32 * 2.0
                    + grid.noise[up] as f32 * 2.0
                    + grid.noise[upleft] as f32;
                n * variance / (9.0 * 127.0) * look.grain + anim
            };

            // ---- 明暗 → 颜色：整张画面的配色**只**发生在这一处 ----
            //
            // 以前「深处偏冷」是这里单独一句 warm = (1-ds)*0.08，和阴影、
            // 斑驳、深度各自为政；现在冷暖和饱和度都是同一张表里的一档，
            // 改一处整张画面跟着走。这也是外观表存在的全部理由。
            let light = look.light(lum);
            for c in 0..3 {
                data[o + c] = clamp_u8(((def.color[c] as f32 + grain) * light[c]) as i32);
            }
            data[o + 3] = 255;
        }
    }

    if !has_glow {
        return;
    }
    let GlowBuf {
        a,
        b,
        horizontal,
        vertical,
        ..
    } = glow;

    // ---- 可分离模糊：横向 1-2-3-2-1，纵向同样 ----
    const K: [f32; 5] = [1.0, 2.0, 3.0, 2.0, 1.0];
    let norm = 9.0;
    for y in 0..lh {
        let span = &horizontal[y];
        if span.is_empty() {
            continue;
        }
        for out in &mut vertical[y.saturating_sub(2)..(y + 3).min(lh)] {
            out.start = out.start.min(span.start);
            out.end = out.end.max(span.end);
        }
        for x in span.clone() {
            let mut acc = [0.0f32; 3];
            for t in 0..5 {
                let sx = (x + t).saturating_sub(2).min(lw - 1);
                let o = (y * lw + sx) * 3;
                for c in 0..3 {
                    acc[c] += a[o + c] * K[t];
                }
            }
            let o = (y * lw + x) * 3;
            for c in 0..3 {
                b[o + c] = acc[c] / norm;
            }
        }
    }
    for y in 0..lh {
        for x in vertical[y].clone() {
            let mut acc = [0.0f32; 3];
            for t in 0..5 {
                let sy = (y + t).saturating_sub(2).min(lh - 1);
                let o = (sy * lw + x) * 3;
                for c in 0..3 {
                    acc[c] += b[o + c] * K[t];
                }
            }
            let o = (y * lw + x) * 3;
            for c in 0..3 {
                a[o + c] = acc[c] / norm;
            }
        }
    }

    // ------------------------------------------------------------------
    // 第三遍：双线性放大 + screen 混合
    // ------------------------------------------------------------------
    //
    // screen 混合而不是直接相加：`255 - (255-底)*(255-光)/255`。
    // 它在低亮度时近似加法，在接近 255 时自然收敛 —— 所以光照再强也不会爆白，
    // 这也是为什么火和岩浆可以把 glow 直接关掉、交给粒子层的柔光去表达。
    const GAIN: f32 = 1.2;
    for vy in 0..view.h {
        let fy = (vy as f32 + 0.5) / 2.0 - 0.5;
        let y0 = fy.floor();
        let ty = fy - y0;
        let y0 = y0.max(0.0) as usize;
        let y1 = (y0 + 1).min(lh - 1);
        // 双线性插值同时读取相邻两行、两列，额外留出一格边缘。
        let start = vertical[y0].start.min(vertical[y1].start);
        let end = vertical[y0].end.max(vertical[y1].end);
        if start >= end {
            continue;
        }
        for vx in (start * 2).saturating_sub(2)..(end * 2 + 2).min(view.w) {
            let fx = (vx as f32 + 0.5) / 2.0 - 0.5;
            let x0 = fx.floor();
            let tx = fx - x0;
            let x0 = x0.max(0.0) as usize;
            let x1 = (x0 + 1).min(lw - 1);
            let o00 = (y0 * lw + x0) * 3;
            let o01 = (y0 * lw + x1) * 3;
            let o10 = (y1 * lw + x0) * 3;
            let o11 = (y1 * lw + x1) * 3;
            let px = (vy * view.w + vx) * 4;
            for c in 0..3 {
                let top = a[o00 + c] * (1.0 - tx) + a[o01 + c] * tx;
                let bot = a[o10 + c] * (1.0 - tx) + a[o11 + c] * tx;
                // Reinhard 色调映射：把「再亮也有限」这件事写进算法。
                // 不做这一步，一条密集的辉光石矿脉会直接把附近烧成纯白。
                let raw = (top * (1.0 - ty) + bot * ty) * GAIN;
                let light = raw * 255.0 / (raw + 255.0);
                if light < 0.5 {
                    continue;
                }
                let base = data[px + c] as f32;
                let out = 255.0 - (255.0 - base) * (255.0 - light.min(255.0)) / 255.0;
                data[px + c] = out.clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[inline(always)]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// HUD 文案。刻意只用 ASCII——Bevy 内置字体只有拉丁字形，
/// 中文会渲染成空白方块（窗口标题不受影响，那是操作系统画的）。
pub fn update_hud(
    mut frame: Local<u32>,
    scripts: Res<Scripts>,
    world: Res<SharedWorld>,
    brush: Res<crate::input::Brush>,
    game_mode: Res<crate::input::GameMode>,
    selection: Res<crate::input::Selection>,
    ctl: Res<crate::ctl::SimCtl>,
    look: Res<LookRes>,
    mut q: Query<&mut Text, With<HudText>>,
    lab: Res<crate::bridge::LabMode>,
) {
    if lab.on {
        return;
    }
    *frame = frame.wrapping_add(1);
    // 文本排版不便宜（要走一遍字体 shaping），每 6 帧刷一次足够 ——
    // 60Hz 跳动的数字人眼根本读不过来。
    //
    // 顺带也大幅减少了下面那个已知问题的触发次数：Bevy 精简构建下
    // ICU4X 缺中文分词模型，每次排版 CJK 文本都会往 stderr 打一条告警。
    // 详见 README「已知问题」。把刷新率从 60Hz 降到 10Hz，噪音也少了六倍。
    if *frame % 6 != 0 {
        return;
    }

    let (mat_name, total, alive, hud, php) = {
        let w = world.lock();
        (
            w.mats.name(selection.current()).to_string(),
            w.grid.chunk_count(),
            w.grid.h * w.grid.w - w.grid.count(crate::engine::ID_VOID),
            w.hud.clone(),
            w.sprites.player_hp(),
        )
    };
    // 玩家生命：活着显示数值，死了显示「重生中」。
    let hp_line = match php {
        Some((hp, max)) => format!("生命 {:.0}/{:.0}", hp.max(0.0), max),
        None => "阵亡 · 重生中…".to_string(),
    };
    let action = if game_mode.edit {
        if brush.erase {
            "编辑 · 左键擦除"
        } else {
            "编辑 · 左键绘制"
        }
    } else {
        "战斗 · 左键发射火花弹"
    };
    let hp_line = format!("{hp_line}   {action}   [F] 切换");

    // 脚本写的那一行（`w.hud(...)`）。空串就整行不占位，
    // 别让「某个脚本还没跑起来」在 HUD 上留一条空行。
    let hud_line = if hud.is_empty() {
        String::new()
    } else {
        format!("{hud}\n")
    };

    let state = if ctl.paused { "已暂停" } else { "运行中" };
    let s = &ctl.stats;

    // HUD 现在是中文的 —— 前提是加载了带 CJK 字形的字体（见 `UiFont`）。
    let text = format!(
        "晶胞 / Jingbao —— Rust 内核 + Python 胶水\n\
         元素：{mat_name}（{}/{}）   外观 {look_name}   笔刷半径 {}   {hp_line}\n\
         模拟：{state}   步数 {}   倍速 x{}   单步 {:.2} 毫秒   活跃区块 {}/{total}\n\
         运动：移动 {}   反应 {}   Python 请求 {} 行为 / {} 反应\n\
         内容：{} 元素 · {} 反应 · {} 行为 · {} 钩子\n\
         存活：{alive} 格      Python 调用 {}   跳过 {}   错误 {}\n\
         {hud_line}\
         按键：A/D 移动   W 跳   B 换笔   G 落阵   P 预制件   S火球 O天雷 I冰锥 Z毒气 V树木 U黑洞\n\
         \x20          Tab/E/Q 或滚轮 选元素   1-0 跳转   [ ] 笔刷   X 擦除\n\
         \x20          编辑时右键擦除   Esc 开/关界面（打开时笔刷停用）\n\
         \x20          C 清空   N 重建地形   R 视角复位   +/- 缩放   空格 暂停   F5 热重载   F11 全屏",
        selection.index + 1,
        selection.len(),
        brush.radius,
        ctl.tick,
        ctl.steps_per_tick,
        ctl.step_us / 1000.0,
        s.active_chunks,
        ctl.moved_total,
        ctl.reacted_total,
        s.behavior_requests,
        s.reaction_requests,
        scripts.0.mats.len().saturating_sub(1),
        scripts.0.reactions.total(),
        scripts.0.behavior_count(),
        scripts.0.hook_count(),
        ctl.py_called,
        ctl.py_skipped,
        ctl.py_errors,
        look_name = look.0.name,
    );

    for mut t in &mut q {
        if t.0 != text {
            t.0 = text.clone();
        }
    }
}

// ---------------------------------------------------------------------------
// 元素面板
// ---------------------------------------------------------------------------
//
// 为什么需要它：数字键只有 10 个，元素数量却会一直涨（现在 13 个，随手加几个
// 就超了）。面板把**所有**元素都列出来，并高亮当前选中的那一个，
// 这样「现在能画什么」永远是一眼可见的，而不是靠记快捷键。

/// 面板一行对应的元素槽位（不是元素 id，是 `Selection::ids` 的下标）。
#[derive(Component)]
pub struct PaletteLabel(pub usize);

/// 面板最多显示多少行。窗口较小时随选中项滚动。
pub const PALETTE_CAP: usize = 40;

/// 启动时铺好固定数量的行（用 `display: none` 隐藏多余的行）。
///
/// 之所以「预铺 + 隐藏」而不是「热重载时重建」：Bevy 里动态增删 UI 子节点
/// 需要处理层级与命令队列，代码复杂且容易出错；而面板行数上限本来就不大，
/// 预铺 40 行只有 40 个实体，代价可以忽略。
pub fn setup_palette(
    mut commands: Commands,
    ui_font: Res<UiFont>,
    lab: Option<Res<crate::bridge::LabMode>>,
) {
    if lab.is_some_and(|v| v.on) {
        return;
    }
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(8.0),
                top: Val::Px(8.0),
                width: Val::Px(178.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.68)),
        ))
        .with_children(|parent| {
            for i in 0..PALETTE_CAP {
                parent.spawn((
                    Text::new(""),
                    font_at(11.5, &ui_font),
                    no_wrap(),
                    TextColor(Color::WHITE),
                    Node {
                        padding: UiRect::axes(Val::Px(4.0), Val::Px(1.0)),
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    PaletteLabel(i),
                ));
            }
        });
}

/// 只在选项、材质表或可见行数变化时重排面板。
pub fn update_palette(
    world: Res<SharedWorld>,
    selection: Res<crate::input::Selection>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut last_count: Local<Option<usize>>,
    mut q: Query<(
        &PaletteLabel,
        &mut Text,
        &mut BackgroundColor,
        &mut TextColor,
        &mut Node,
    )>,
) {
    let height = windows.single().map_or(675.0, Window::height);
    let capacity = (((height - 24.0) / 18.0) as usize).clamp(1, PALETTE_CAP);
    let count = selection.len().min(capacity);
    if *last_count == Some(count) && !selection.is_changed() {
        return;
    }
    *last_count = Some(count);
    let first = selection
        .index
        .saturating_sub(count / 2)
        .min(selection.len() - count);
    let w = world.lock();

    for (label, mut text, mut bg, mut tc, mut node) in &mut q {
        if label.0 >= count {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        }
        if node.display == Display::None {
            node.display = Display::Flex;
        }
        let i = first + label.0;
        let id = selection.ids[i];
        let def = w.mats.get(id);
        let selected = i == selection.index;

        let s = if selected {
            format!("> {:>2} {}", i + 1, def.name)
        } else {
            format!("  {:>2} {}", i + 1, def.name)
        };
        if text.0 != s {
            text.0 = s;
        }

        // 底色用元素本身的颜色：一眼就知道每个元素长什么样。
        // 选中行用高不透明度、未选中用低不透明度，而不是换颜色，
        // 这样色相关系（哪种是绿的、哪种是橙的）始终可读。
        let c = Color::srgb_u8(def.color[0], def.color[1], def.color[2]);
        if selected {
            bg.0 = c.with_alpha(0.92);
            let [r, g, b] = def.color;
            let brightness = 299 * r as u32 + 587 * g as u32 + 114 * b as u32;
            tc.0 = if brightness < 140_000 {
                Color::WHITE
            } else {
                Color::srgb(0.04, 0.05, 0.07)
            };
        } else {
            bg.0 = c.with_alpha(0.22);
            tc.0 = Color::srgb(0.85, 0.90, 0.95);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_scrolls_to_last_material_and_wraps() {
        let mut app = App::new();
        let world = SharedWorld::new(16, 16);
        let ids = (1..=41)
            .map(|i| {
                world.lock().mats.insert(MaterialDef {
                    name: format!("mat{i}"),
                    ..default()
                })
            })
            .collect();
        app.insert_resource(world)
            .insert_resource(crate::input::Selection { ids, index: 40 })
            .insert_resource(UiFont(Handle::default()))
            .add_systems(Startup, setup_palette)
            .add_systems(Update, update_palette);
        for expected in ["> 41 mat41", ">  1 mat1"] {
            app.update();
            let w = app.world_mut();
            let mut q = w.query::<(&Text, &Node)>();
            let selected: Vec<_> = q
                .iter(w)
                .filter(|(t, n)| n.display != Display::None && t.0.starts_with('>'))
                .map(|(t, _)| t.0.as_str())
                .collect();
            assert_eq!(selected, [expected]);
            w.resource_mut::<crate::input::Selection>().next();
        }
    }

    #[test]
    fn glow_buffer_reuse_matches_fresh_at_odd_sized_edges() {
        let mut mats = crate::engine::MaterialRegistry::new();
        let lamp = mats.insert(MaterialDef {
            name: "lamp".into(),
            glow: 1.0,
            color: [240, 120, 12],
            ..default()
        });
        let mut grid = Grid::new(39, 25);
        let view = Viewport {
            w: 39,
            h: 25,
            ..default()
        };
        let mut glow = GlowBuf::default();
        for pos in [Some((38, 24)), None, Some((0, 0)), Some((22, 13))] {
            grid.clear();
            if let Some((x, y)) = pos {
                grid.set(mats.defs(), x, y, lamp);
            }
            let draw = |buf: &mut GlowBuf| {
                let mut data = vec![0; view.w * view.h * 4];
                paint_cells(
                    &grid,
                    mats.defs(),
                    &Look::default(),
                    &view,
                    &mut data,
                    buf,
                    &mut LightField::default(),
                    0.0,
                    0,
                );
                data
            };
            assert_eq!(draw(&mut glow), draw(&mut GlowBuf::default()));
        }
    }
}
