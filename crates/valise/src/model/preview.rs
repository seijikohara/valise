//! The preview of a file in an archive.

use std::{io::Cursor, sync::Arc};

use gpui_kit::{RenderImage, SharedString, SvgRenderer};
use image::{
    DynamicImage, Frame, GenericImageView as _, ImageDecoder as _, ImageFormat, ImageReader, Limits,
};
use valise_core::{Archive, Control, EntryId, Error, decode_text};

use super::kind::{ImageKind, Viewer, viewer};

/// The largest part of a file that the app reads for the preview.
const READ_LIMIT: usize = 8 * 1024 * 1024;
/// The largest part of a text that the app shows. A narrow column with more text
/// takes too long.
const TEXT_LIMIT: usize = 1024 * 1024;
/// The largest text with colors. The colors need much more time than the text.
const COLOR_LIMIT: usize = 256 * 1024;
/// The largest size of a picture in pixels. The preview shows it on a Retina screen.
const PICTURE_SIZE: u32 = 560;
/// The largest amount of memory for the decoder of a picture.
const DECODER_MEMORY: u64 = 512 * 1024 * 1024;
/// The scale of a drawing. The library adds a factor of 2 for smooth lines.
const DRAWING_SCALE: f32 = 1.;
const SMOOTH_FACTOR: u32 = 2;

/// The elements of a drawing that can read other files of this Mac.
const EXTERNAL_PARTS: [&str; 4] = ["<image", ":image", "feImage", "<!ENTITY"];

/// What the app shows of a file.
#[derive(Clone, Debug)]
pub enum Preview {
    Picture {
        image: Arc<RenderImage>,
        /// The size of the original picture in pixels.
        size: (u32, u32),
    },
    Text {
        text: SharedString,
        /// The name of the programming language for the colors.
        language: SharedString,
        /// Whether `text` contains the whole file.
        is_complete: bool,
    },
    /// The reason why the file has no preview.
    Nothing(SharedString),
}

/// Reads the start of a file, and prepares its preview. Call the function in a
/// background thread.
///
/// # Errors
///
/// Returns an error if the archive is not readable, or if the password is wrong.
pub fn load(
    archive: &Archive,
    id: EntryId,
    password: Option<&str>,
    language: Option<&str>,
    drawings: &SvgRenderer,
    control: &Control,
) -> Result<Preview, Error> {
    let name = &archive.entry(id).name;
    let Some(viewer) = viewer(name) else {
        return Ok(Preview::Nothing(SharedString::default()));
    };
    let start = archive.read(id, READ_LIMIT, password, control)?;
    let (data, is_complete) = (start.data, start.is_complete);
    Ok(match viewer {
        Viewer::Image(_) if !is_complete => {
            Preview::Nothing("The picture is too large for the preview".into())
        }
        Viewer::Image(ImageKind::Svg) => match draw(&data, drawings) {
            Some(preview) => preview,
            None => show_text(name, &data, is_complete, language),
        },
        Viewer::Image(kind) => decode(&data, kind)
            .unwrap_or_else(|_| Preview::Nothing("The picture is damaged".into())),
        Viewer::Text => show_text(name, &data, is_complete, language),
    })
}

fn show_text(name: &str, data: &[u8], is_complete: bool, language: Option<&str>) -> Preview {
    let is_complete = is_complete && data.len() <= TEXT_LIMIT;
    let data = &data[..data.len().min(TEXT_LIMIT)];
    let Some(text) = decode_text(data, is_complete, language) else {
        return Preview::Nothing("This type of file has no preview".into());
    };
    if text.is_empty() {
        return Preview::Nothing("The file is empty".into());
    }
    let language = if data.len() > COLOR_LIMIT {
        "text".to_owned()
    } else {
        programming_language(name)
    };
    Preview::Text {
        text: text.into(),
        language: language.into(),
        is_complete,
    }
}

/// Returns the name of the language that selects the colors.
fn programming_language(name: &str) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    match extension.to_lowercase().as_str() {
        "" => stem.to_lowercase(),
        "h" | "m" => "c".to_owned(),
        "mjs" | "cjs" | "jsx" => "js".to_owned(),
        "mts" | "tsx" => "ts".to_owned(),
        "zsh" | "bash" | "command" => "sh".to_owned(),
        "plist" | "xsd" | "gpx" | "kml" | "svg" => "xml".to_owned(),
        "geojson" | "jsonl" => "json".to_owned(),
        extension => extension.to_owned(),
    }
}

/// Reads a picture, and makes it small.
fn decode(data: &[u8], kind: ImageKind) -> image::ImageResult<Preview> {
    let format = match kind {
        ImageKind::Png => ImageFormat::Png,
        ImageKind::Jpeg => ImageFormat::Jpeg,
        ImageKind::Gif => ImageFormat::Gif,
        ImageKind::WebP => ImageFormat::WebP,
        ImageKind::Svg => unreachable!("the renderer of the drawings reads SVG"),
    };
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    // A small file can contain a picture that needs all memory.
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODER_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    let size = picture.dimensions();
    if size.0.max(size.1) > PICTURE_SIZE {
        picture = picture.thumbnail(PICTURE_SIZE, PICTURE_SIZE);
    }
    let mut pixels = picture.into_rgba8();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        // The graphics card expects blue first.
        pixel.swap(0, 2);
    }
    let image = Arc::new(RenderImage::new(vec![Frame::new(pixels)]));
    Ok(Preview::Picture { image, size })
}

/// Draws an SVG file. Returns `None` if the drawing is damaged, or if it could read
/// other files.
fn draw(data: &[u8], drawings: &SvgRenderer) -> Option<Preview> {
    let text = std::str::from_utf8(data).ok()?;
    if EXTERNAL_PARTS.iter().any(|part| text.contains(part)) {
        return None;
    }
    let image = drawings.render_single_frame(data, DRAWING_SCALE).ok()?;
    let side = |pixels: i32| u32::try_from(pixels).unwrap_or_default() / SMOOTH_FACTOR;
    let size = image.size(0);
    let size = (side(size.width.into()), side(size.height.into()));
    Some(Preview::Picture { image, size })
}

#[cfg(test)]
mod tests {
    use image::RgbImage;

    use super::*;
    use crate::testing::{archive, archive_file};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::new();
        RgbImage::new(width, height)
            .write_to(&mut Cursor::new(&mut data), ImageFormat::Png)
            .unwrap();
        data
    }

    fn preview(name: &str, data: &[u8]) -> Preview {
        let folder = crate::testing::folder();
        let path = archive_file(folder.path(), "a.zip", &[(name, data)]);
        let archive = crate::testing::open(&path);
        let drawings = SvgRenderer::new(Arc::new(()));
        let id = archive.roots()[0];
        load(&archive, id, None, None, &drawings, &Control::default()).unwrap()
    }

    #[test]
    fn a_large_picture_becomes_small() {
        let Preview::Picture { image, size } = preview("a.png", &png(1_400, 700)) else {
            panic!("the picture has a preview");
        };
        assert_eq!(size, (1_400, 700));
        assert_eq!(i32::from(image.size(0).width), 560);
        assert_eq!(i32::from(image.size(0).height), 280);
    }

    #[test]
    fn a_damaged_picture_has_an_explanation() {
        let result = preview("a.png", &png(40, 40)[..60]);
        assert!(matches!(result, Preview::Nothing(text) if text.contains("damaged")));
    }

    #[test]
    fn a_drawing_cannot_read_other_files() {
        const START: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"30\" height=\"20\">";
        let safe = preview(
            "a.svg",
            format!("{START}<path d=\"M0 0h9v9z\"/></svg>").as_bytes(),
        );
        assert!(matches!(safe, Preview::Picture { size: (30, 20), .. }));
        let unsafe_part = format!("{START}<image href=\"/etc/hosts\"/></svg>");
        let text = preview("a.svg", unsafe_part.as_bytes());
        assert!(matches!(text, Preview::Text { .. }));
    }

    #[test]
    fn the_content_decides_whether_a_file_is_text() {
        let text = preview("a.unknown", b"Monday");
        assert!(matches!(text, Preview::Text { text, is_complete: true, .. } if text == "Monday"));
        assert!(matches!(
            preview("b.unknown", &[0, 1, 2]),
            Preview::Nothing(_)
        ));
        assert!(matches!(preview("c.txt", b""), Preview::Nothing(_)));
        let long = "word ".repeat(TEXT_LIMIT / 5 + 1);
        let Preview::Text {
            language,
            is_complete,
            ..
        } = preview("d.rs", long.as_bytes())
        else {
            panic!("the text has a preview");
        };
        assert!(!is_complete);
        assert_eq!(language, "text");
    }

    #[test]
    fn a_folder_has_no_data() {
        let archive = archive(&[("trip/a.txt", b"a")]);
        let drawings = SvgRenderer::new(Arc::new(()));
        let id = archive.roots()[0];
        assert!(load(&archive, id, None, None, &drawings, &Control::default()).is_err());
    }

    #[test]
    fn the_name_selects_the_language() {
        assert_eq!(programming_language("a.RS"), "rs");
        assert_eq!(programming_language("Makefile"), "makefile");
        assert_eq!(programming_language("Info.plist"), "xml");
    }
}
