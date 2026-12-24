//! 极简 PNG 编码器 —— **不引入任何新依赖**。
//!
//! 为什么自己写：项目的 `cargo` 是离线模式（`.cargo/config.toml` 里
//! `offline = true`），随便加一个 `png` crate 都会让构建在这台机器上失败。
//! 而这里要的功能小得可怜：8 位 RGBA、不用滤波、zlib 只用 **stored（不压缩）块**。
//! PNG 规范里这一部分只有几百行不到的规则，手写反而最稳。
//!
//! 用途只有一个：`cargo run -- --vfx-sheet <目录>` 时把无头渲染的缓冲写成
//! contact sheet（连拍图），让人（和 AI）用眼睛验收粒子层。
//! 游戏运行路径完全不经过这里。

/// 把 RGBA8 像素缓冲编码成 PNG 字节。
///
/// * `w` / `h` 必须与 `px.len() == w * h * 4` 对得上。
/// * 输出没有元数据（不写 tEXt / gAMA），越简单越好。
pub fn encode_rgba(w: usize, h: usize, px: &[u8]) -> Vec<u8> {
    assert!(px.len() >= w * h * 4, "像素缓冲长度和尺寸对不上");

    // ---- 原始扫描线：每行前面加一个 0（filter type = None）----
    let mut raw = Vec::with_capacity((w * 4 + 1) * h);
    for y in 0..h {
        raw.push(0u8); // 不做滤波：数据量小、实现简单，压缩率无所谓
        let row = &px[y * w * 4..(y + 1) * w * 4];
        raw.extend_from_slice(row);
    }

    let mut out = Vec::with_capacity(raw.len() + 1024);
    // ---- 8 字节签名 ----
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    // ---- IHDR ----
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.push(8); // 位深
    ihdr.push(6); // 颜色类型 6 = RGBA
    ihdr.push(0); // 压缩方法
    ihdr.push(0); // 滤波方法
    ihdr.push(0); // 非隔行
    write_chunk(&mut out, b"IHDR", &ihdr);

    // ---- IDAT：zlib 包装的 stored deflate 块 ----
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    z.push(0x78); // CMF：deflate，32K 窗口
    z.push(0x01); // FLG：不压缩、无字典、校验位合法
    let mut rest = raw.as_slice();
    loop {
        let take = rest.len().min(65535);
        let last = take == rest.len();
        z.push(if last { 1 } else { 0 }); // BFINAL + BTYPE=00
        z.extend_from_slice(&(take as u16).to_le_bytes()); // LEN
        z.extend_from_slice(&(!(take as u16)).to_le_bytes()); // NLEN
        z.extend_from_slice(&rest[..take]);
        rest = &rest[take..];
        if last {
            break;
        }
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    write_chunk(&mut out, b"IDAT", &z);

    // ---- IEND ----
    write_chunk(&mut out, b"IEND", &[]);
    out
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// CRC-32（IEEE 802.3）。PNG 每个 chunk 都要。
fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// Adler-32。zlib 流尾校验。
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}
