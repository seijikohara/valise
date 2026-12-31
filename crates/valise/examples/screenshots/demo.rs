//! Invented archives with the luggage of a trip.

use std::{
    fs::{self, File},
    io::Cursor,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result};
use encoding_rs::SHIFT_JIS;
use image::{ImageFormat, Rgb, RgbImage};
use valise_core::{Control, CreateOptions, create};

/// 12 October 2026, 09:20 UTC.
const FIRST_DAY: u64 = 1_791_796_800;
const DAY: u64 = 86_400;

const ITINERARY: &str = "\
# Kyoto in five days

| Day | Morning | Afternoon |
| --- | --- | --- |
| Monday | Arrive at Kansai airport | Train to Kyoto |
| Tuesday | Fushimi Inari | Nishiki market |
| Wednesday | Arashiyama | Bamboo grove |
| Thursday | Kinkaku-ji | Tea with Mina |
| Friday | Philosopher's path | Fly home |

## Remember

- The hotel keeps the luggage until **16:00**.
- Leo has the train tickets.
";

const COSTS: &str = "\
\"\"\"Divides the costs of the trip among the travelers.\"\"\"

from dataclasses import dataclass

TRAVELERS = [\"Mina\", \"Leo\", \"Ana\"]


@dataclass
class Cost:
    payer: str
    amount: float  # in euros


def balance(costs: list[Cost]) -> dict[str, float]:
    \"\"\"Returns how much each traveler gets back.\"\"\"
    share = sum(cost.amount for cost in costs) / len(TRAVELERS)
    paid = {name: 0.0 for name in TRAVELERS}
    for cost in costs:
        paid[cost.payer] += cost.amount
    return {name: round(paid[name] - share, 2) for name in TRAVELERS}
";

/// Creates the files of the trip, and returns their folder.
pub fn trip_files(home: &Path) -> Result<PathBuf> {
    let folder = home.join("Documents/Trip to Kyoto");
    if folder.exists() {
        return Ok(folder);
    }
    let mut seed = 1;
    let photos = [
        ("Fushimi Inari.jpg", 0.03, 3_140_000),
        ("Arashiyama.jpg", 0.33, 2_310_000),
        ("Kinkaku-ji.jpg", 0.12, 1_870_000),
        ("Nishiki market.jpg", 0.08, 940_000),
        ("Tea house.jpg", 0.25, 612_000),
        ("Night train.jpg", 0.62, 388_000),
    ];
    for (index, (name, hue, size)) in photos.into_iter().enumerate() {
        let mut data = photo(hue)?;
        data.extend(noise(size - data.len(), &mut seed));
        write(&folder.join("Photos").join(name), &data, 1 + index as u64)?;
    }
    let files: [(&str, Vec<u8>, u64); 9] = [
        ("Bamboo grove.mov", noise(4_210_000, &mut seed), 3),
        ("Tickets/Flight AMS-KIX.pdf", noise(486_000, &mut seed), 0),
        ("Tickets/Shinkansen.pdf", noise(231_000, &mut seed), 0),
        ("Tickets/ホテル予約確認書.pdf", noise(342_000, &mut seed), 0),
        ("Walks.gpx", walks(&mut seed), 2),
        ("Phrasebook.apk", noise(1_460_000, &mut seed), 0),
        ("Budget.numbers", noise(154_000, &mut seed), 4),
        ("Itinerary.md", ITINERARY.into(), 0),
        ("split_costs.py", COSTS.into(), 5),
    ];
    for (name, data, day) in files {
        write(&folder.join(name), &data, day)?;
    }
    write(&folder.join("旅程表.txt"), "旅程".repeat(300).as_bytes(), 0)?;
    write(&folder.join(".DS_Store"), &noise(6_148, &mut seed), 0)?;
    for name in ["Photos", "Tickets", ""] {
        File::open(folder.join(name))?.set_modified(time(5))?;
    }
    Ok(folder)
}

/// Creates files whose names do not work on Windows, and returns their folder.
pub fn notes(home: &Path) -> Result<PathBuf> {
    let folder = home.join("Documents/Travel notes");
    for name in [
        "Where to eat?.txt",
        "Tea: matcha.txt",
        "Gion \"by night\".txt",
        "map.txt",
        "Map.txt",
        "Costs.txt",
    ] {
        write(&folder.join(name), b"Ask Ana Silva", 3)?;
    }
    Ok(folder)
}

/// Creates the archive of the trip.
pub fn trip(home: &Path) -> Result<PathBuf> {
    let archive = home.join("Downloads/Trip to Kyoto.zip");
    if !archive.exists() {
        fs::create_dir_all(home.join("Downloads"))?;
        let options = CreateOptions {
            exclusions: Vec::new(),
            ..CreateOptions::default()
        };
        create(
            &[trip_files(home)?],
            &archive,
            &options,
            &Control::default(),
        )?;
    }
    Ok(archive)
}

/// Creates an archive with two items that have the same path.
pub fn hidden_item(home: &Path) -> Result<PathBuf> {
    let archive = home.join("Downloads/Plans.zip");
    let files = [
        (b"Plan.txt".to_vec(), b"Monday".to_vec()),
        (b"Plan.txt".to_vec(), b"Tuesday".to_vec()),
        (b"Map.pdf".to_vec(), noise(42_000, &mut 3)),
    ];
    write(&archive, &zip(&files)?, 2)?;
    Ok(archive)
}

/// Creates an archive with a password.
pub fn encrypted(home: &Path) -> Result<PathBuf> {
    let archive = home.join("Downloads/Tickets.zip");
    if !archive.exists() {
        fs::create_dir_all(home.join("Downloads"))?;
        let options = CreateOptions {
            password: Some("kyoto".to_owned()),
            ..CreateOptions::default()
        };
        let items = [
            trip_files(home)?.join("Tickets"),
            trip_files(home)?.join("Itinerary.md"),
        ];
        create(&items, &archive, &options, &Control::default())?;
    }
    Ok(archive)
}

/// Returns an archive with encrypted names.
pub fn locked() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../valise_core/tests/fixtures/encrypted-names.7z")
}

/// Returns an archive that Valise cannot change.
pub fn read_only() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../valise_core/tests/fixtures/rar4.rar")
}

/// Creates an archive with wrong data in two files.
pub fn damaged(home: &Path) -> Result<PathBuf> {
    let archive = home.join("Downloads/Photos.zip");
    let mut data = fs::read(trip(home)?)?;
    for name in ["Photos/Arashiyama.jpg", "Itinerary.md"] {
        let position = data
            .windows(name.len())
            .position(|part| part == name.as_bytes())
            .context("The archive contains the name")?;
        // The change is after the extra data of the record.
        for byte in &mut data[position + name.len() + 60..][..8] {
            *byte ^= 0x5A;
        }
    }
    fs::write(&archive, data)?;
    Ok(archive)
}

/// Creates an archive without its end, as after a stopped download.
pub fn incomplete(home: &Path) -> Result<PathBuf> {
    let archive = home.join("Downloads/Half of the trip.zip");
    let data = fs::read(trip(home)?)?;
    fs::write(&archive, &data[..data.len() / 2])?;
    Ok(archive)
}

/// Creates an archive with paths outside the folder of the extraction.
pub fn unsafe_paths(home: &Path) -> Result<PathBuf> {
    let archive = home.join("Downloads/Free maps.zip");
    let files = [
        ("Maps/Kyoto.pdf", noise(420_000, &mut 3)),
        ("Maps/Nara.pdf", noise(310_000, &mut 4)),
        ("../../.zshrc", b"open maps".to_vec()),
        ("/Library/LaunchAgents/maps.plist", b"maps".to_vec()),
    ];
    let files: Vec<_> = files
        .into_iter()
        .map(|(name, data)| (name.as_bytes().to_vec(), data))
        .collect();
    write(&archive, &zip(&files)?, 2)?;
    Ok(archive)
}

/// Creates an archive from Japanese Windows. Its names have no Unicode mark.
pub fn japanese(home: &Path) -> Result<PathBuf> {
    let archive = home.join("Downloads/ryokou.zip");
    let mut seed = 7;
    let mut photo = |hue, size: usize| -> Result<Vec<u8>> {
        let mut data = photo(hue)?;
        data.extend(noise(size - data.len(), &mut seed));
        Ok(data)
    };
    let files = [
        ("京都旅行/写真/伏見稲荷大社.jpg", photo(0.03, 1_480_000)?),
        ("京都旅行/写真/嵐山の竹林.jpg", photo(0.33, 1_120_000)?),
        ("京都旅行/写真/金閣寺.jpg", photo(0.12, 870_000)?),
        ("京都旅行/新幹線の切符.pdf", noise(420_000, &mut 8)),
        ("京都旅行/旅程表.xlsx", noise(96_000, &mut 9)),
        ("京都旅行/持ち物リスト.txt", b"passport".to_vec()),
    ];
    let files: Vec<_> = files
        .into_iter()
        .map(|(name, data)| (SHIFT_JIS.encode(name).0.into_owned(), data))
        .collect();
    write(&archive, &zip(&files)?, 1)?;
    Ok(archive)
}

/// Creates an archive whose names are longer than the columns of the window.
pub fn long_names(home: &Path) -> Result<PathBuf> {
    let name = "All photos of the long walk from Fushimi Inari to the bamboo grove";
    let archive = home.join(format!("Downloads/{name}.zip"));
    let files = [
        (format!("{name}/{name}, first day.jpg"), photo(0.33)?),
        (format!("{name}/{name}, plan.pdf"), noise(96_000, &mut 5)),
        (format!("{name}/{name}.gpx"), noise(48_000, &mut 6)),
        (format!("{name}/{name}.apk"), noise(52_000, &mut 7)),
        (format!("{name}/{name}.bin"), noise(41_000, &mut 8)),
    ];
    let files: Vec<_> = files
        .into_iter()
        .map(|(name, data)| (name.into_bytes(), data))
        .collect();
    write(&archive, &zip(&files)?, 1)?;
    Ok(archive)
}

/// Returns a ZIP file without compression. The names have no Unicode mark.
fn zip(files: &[(Vec<u8>, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut content = Vec::new();
    let mut directory = Vec::new();
    for (name, data) in files {
        let size = u32::try_from(data.len())?.to_le_bytes();
        let mut common = vec![20, 0, 0, 0, 0, 0];
        // The time and the date of MS-DOS: 13 October 2026, 18:30.
        common.extend([0xC0, 0x93, 0x4D, 0x5D]);
        common.extend(checksum(data).to_le_bytes());
        common.extend([size, size].concat());
        common.extend(u16::try_from(name.len())?.to_le_bytes());
        common.extend([0, 0]);
        directory.extend([b"PK\x01\x02\x14\x00", &*common].concat());
        directory.extend([0; 10]);
        directory.extend(u32::try_from(content.len())?.to_le_bytes());
        directory.extend(name);
        content.extend([b"PK\x03\x04", &*common, name, data].concat());
    }
    let start = u32::try_from(content.len())?.to_le_bytes();
    let size = u32::try_from(directory.len())?.to_le_bytes();
    let count = u16::try_from(files.len())?.to_le_bytes();
    content.extend(directory);
    content.extend(
        [
            b"PK\x05\x06\0\0\0\0",
            &count[..],
            &count,
            &size,
            &start,
            b"\0\0",
        ]
        .concat(),
    );
    Ok(content)
}

/// Returns the CRC-32 of the ZIP format.
fn checksum(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xEDB8_8320 & (sum & 1).wrapping_neg())
        })
    })
}

/// Writes a file with a time of the trip.
pub fn write(path: &Path, data: &[u8], day: u64) -> Result<()> {
    fs::create_dir_all(path.parent().context("The path has a folder")?)?;
    fs::write(path, data)?;
    File::options()
        .write(true)
        .open(path)?
        .set_modified(time(day))?;
    Ok(())
}

fn time(day: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(FIRST_DAY + day * DAY)
}

/// Returns bytes that no program can compress.
fn noise(size: usize, seed: &mut u64) -> Vec<u8> {
    (0..size)
        .map(|_| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            seed.to_le_bytes()[0]
        })
        .collect()
}

/// Returns the way of each walk. The text is much larger than its archive.
fn walks(seed: &mut u64) -> Vec<u8> {
    let mut text = String::from("<gpx version=\"1.1\">\n<trk><name>Fushimi Inari</name><trkseg>\n");
    for digits in noise(80_000, seed).chunks(2) {
        let (north, east) = (digits[0], digits[1]);
        text += &format!(
            "<trkpt lat=\"34.96{north:03}\" lon=\"135.77{east:03}\"><ele>140</ele></trkpt>\n"
        );
    }
    text += "</trkseg></trk>\n</gpx>\n";
    text.into_bytes()
}

/// Draws hills behind a gate in the evening.
fn photo(hue: f32) -> Result<Vec<u8>> {
    const WIDTH: u32 = 540;
    const HEIGHT: u32 = 360;
    let mix = |from: [f32; 3], to: [f32; 3], share: f32| {
        let mut color = [0; 3];
        for (channel, value) in color.iter_mut().enumerate() {
            *value = (from[channel] + (to[channel] - from[channel]) * share).clamp(0., 255.) as u8;
        }
        Rgb(color)
    };
    let tint = |shift: f32| 127. + 127. * ((hue + shift) * std::f32::consts::TAU).cos();
    let light = [
        tint(0.) * 0.4 + 150.,
        tint(0.67) * 0.35 + 135.,
        tint(0.33) * 0.3 + 130.,
    ];
    let dark = light.map(|value| value * 0.18);
    let image = RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let (x, y) = (x as f32 / WIDTH as f32, y as f32 / HEIGHT as f32);
        let hill = |offset: f32, height: f32, waves: f32| {
            height + 0.07 * ((x * waves + offset + hue * 9.).sin() + 0.4 * (x * waves * 2.3).sin())
        };
        let (sun_x, sun_y) = (0.68 - x, (0.3 - y) * 0.667);
        let is_sun = sun_x.hypot(sun_y) < 0.06;
        let pillar = |center: f32| (x - center).abs() < 0.013 && y > 0.42;
        let beam = |top: f32, half: f32, height: f32| {
            (x - 0.36).abs() < half && y > top && y < top + height
        };
        if pillar(0.27) || pillar(0.45) || beam(0.4, 0.15, 0.035) || beam(0.5, 0.11, 0.022) {
            mix(dark, [190., 62., 34.], 0.85)
        } else if y > hill(2., 0.86, 5.) {
            mix(dark, light, 0.02)
        } else if y > hill(0.5, 0.7, 7.) {
            mix(dark, light, 0.2)
        } else if y > hill(4., 0.55, 9.) {
            mix(dark, light, 0.45)
        } else if is_sun {
            Rgb([255, 246, 226])
        } else {
            mix(light, [252., 236., 214.], y * 0.9)
        }
    });
    let mut data = Vec::new();
    image.write_to(&mut Cursor::new(&mut data), ImageFormat::Jpeg)?;
    Ok(data)
}
