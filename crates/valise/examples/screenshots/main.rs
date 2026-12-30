//! Renders the windows with invented archives and saves the images.
//!
//! The example uses the headless renderer of GPUI, so it needs no permission to
//! record the screen. The images contain no data of this Mac.
//!
//! ```sh
//! cargo run --package valise --example screenshots -- docs/images
//! ```
//!
//! A name after the folder renders only the scenes whose names contain it. With
//! `--all`, the example also renders the states that the documentation does not
//! show.

mod demo;
mod scenes;

use std::{fs::File, io::BufWriter, path::Path};

use anyhow::{Context as _, Result, ensure};
use gpui_kit::WindowAppearance;
use image::{
    DynamicImage, RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};

use crate::scenes::{DOCUMENTED, OTHER};

fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let folder = arguments.next().context("Pass the folder for the images")?;
    let (options, names): (Vec<_>, Vec<_>) =
        arguments.partition(|argument| argument.starts_with("--"));
    let has_all = options.iter().any(|option| option == "--all");

    let home = tempfile::tempdir()?;
    let home = home.path().canonicalize()?;
    // SAFETY: the program has no other threads yet.
    unsafe { std::env::set_var("HOME", &home) };
    let other = if has_all || !names.is_empty() {
        OTHER
    } else {
        &[]
    };
    let mut count = 0;
    for (name, render) in DOCUMENTED.iter().chain(other) {
        if !names.is_empty() && !names.iter().any(|part| name.contains(part.as_str())) {
            continue;
        }
        for (suffix, appearance) in [
            ("light", WindowAppearance::Light),
            ("dark", WindowAppearance::Dark),
        ] {
            let name = format!("{name}-{suffix}");
            let image =
                render(&home, appearance).with_context(|| format!("Failed to render {name}"))?;
            save(Path::new(&folder), &name, image)?;
            count += 1;
        }
    }
    ensure!(count > 0, "No scene has this name");
    Ok(())
}

fn save(folder: &Path, name: &str, image: RgbaImage) -> Result<()> {
    let path = folder.join(format!("{name}.png"));
    std::fs::create_dir_all(folder)?;
    let file = BufWriter::new(File::create(&path)?);
    // The window is opaque, so the image needs no transparency.
    let image = DynamicImage::from(DynamicImage::from(image).into_rgb8());
    image.write_with_encoder(PngEncoder::new_with_quality(
        file,
        CompressionType::Best,
        FilterType::Adaptive,
    ))?;
    println!("{}", path.display());
    Ok(())
}
