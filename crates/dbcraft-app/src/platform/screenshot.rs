use std::fs::File;
use std::io::{self, BufWriter};
use std::path::Path;

pub fn save_png(path: &Path, image: &egui::ColorImage) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        image.size[0] as u32,
        image.size[1] as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
    for pixel in &image.pixels {
        let [red, green, blue, alpha] = pixel.to_array();
        rgba.extend_from_slice(&[red, green, blue, alpha]);
    }
    writer
        .write_image_data(&rgba)
        .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(())
}
