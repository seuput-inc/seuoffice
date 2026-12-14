use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

#[derive(Debug, Clone, PartialEq)]
pub struct Rgba {
    pub pixels: Vec<u8>,
    pub width: usize,
    pub height: usize,
}
pub fn encode_png(bitmap: &Rgba) -> Result<Vec<u8>, String> {
    let width = u32::try_from(bitmap.width).map_err(|_| "PNG width overflow")?;
    let height = u32::try_from(bitmap.height).map_err(|_| "PNG height overflow")?;
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&bitmap.pixels, width, height, ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}
