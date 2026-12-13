//! 图片元信息（zed project::image_store::ImageMetadata 同构）：打开期一次
//! 解析进 FileTab，渲染帧零调用。两段式——header 同步头解析（µs 级）开
//! 打开瞬间就给占位棋盘格真实宽高；colors 后台单帧解码补齐（zed
//! load_image_metadata 异步同构），供状态栏「N channels, M bits per pixel」。

#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageMeta {
    pub width: u32,
    pub height: u32,
    pub file_size: u64,
    /// (通道数, 每通道位深)，zed ImageColorInfo 同构。None = 后台解码未完
    /// 或色型不在映射表（zed from_color_type 对 Float/CMYK 等同样返 None）
    pub colors: Option<(u8, u8)>,
}

impl ImageMeta {
    /// 同步头解析：只读文件头即返。tiff/ico/pnm 未启用 image feature →
    /// with_guessed_format 报 Unsupported → None（占位回退见 surfaces.rs）
    pub(crate) fn header(bytes: &[u8]) -> Option<Self> {
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        Some(Self {
            width,
            height,
            file_size: bytes.len() as u64,
            colors: None,
        })
    }

    /// 单帧完整解码取色型（zed compute_metadata_from_bytes 同构；GifDecoder
    /// 的 decode 只解第一帧，动画不会整段重解）。后台线程调用。
    pub(crate) fn colors_of(bytes: &[u8]) -> Option<(u8, u8)> {
        let img = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?;
        Self::colors_from(img.color())
    }

    /// zed ImageColorInfo::from_color_type 的 ColorType 直映版（DynamicImage
    /// ::color() 的域就是这八种 + Float；Float 在 zed 同样落 None）
    fn colors_from(ct: image::ColorType) -> Option<(u8, u8)> {
        let (channels, bits_per_channel) = match ct {
            image::ColorType::L8 => (1, 8),
            image::ColorType::L16 => (1, 16),
            image::ColorType::La8 => (2, 8),
            image::ColorType::La16 => (2, 16),
            image::ColorType::Rgb8 => (3, 8),
            image::ColorType::Rgb16 => (3, 16),
            image::ColorType::Rgba8 => (4, 8),
            image::ColorType::Rgba16 => (4, 16),
            _ => return None,
        };
        Some((channels, bits_per_channel))
    }
}
