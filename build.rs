// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Renders the logo to icons: `icon.rgba` for the window on Linux, `icon.png` for the app on macOS, and
//! `alp.ico`, which goes into the Windows executable with the version details.

use std::{
    env,
    error::Error,
    fs::{self, File},
    io::Cursor,
    path::PathBuf,
};

use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Resolvers, Tree},
};

const LOGO: &str = "assets/logo.svg";
/// The sizes Windows asks for at display scales from 100% to 250%, plus the large Explorer view.
const WINDOWS_SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 80, 256];
/// Must match `ICON_SIZE` in `src/platform/linux.rs`.
const LINUX_SIZE: u32 = 128;
/// The largest size in a macOS icon. `installer/macos/build.sh` makes the smaller ones.
const MACOS_SIZE: u32 = 1024;
/// The tile that icons have on macOS, in the size and place that Apple uses.
const MACOS_TILE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024">
  <rect x="100" y="100" width="824" height="824" rx="185" fill="#F3F6FF"/>
</svg>"##;
/// How much of the macOS icon the logo takes.
const MACOS_LOGO: f32 = 0.66;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={LOGO}");

    let logo =
        Tree::from_data(&fs::read(LOGO)?, &Options::default(), &Resolvers::default())?;
    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    match env::var("CARGO_CFG_TARGET_OS")?.as_str() {
        "windows" => embed_icon(&logo, out_dir.join("alp.ico")),
        "linux" => Ok(fs::write(out_dir.join("icon.rgba"), render(&logo, LINUX_SIZE)?.rgba_data())?),
        "macos" => render_on_tile(&logo, out_dir.join("icon.png")),
        _ => Ok(()),
    }
}

fn render(logo: &Tree, size: u32) -> Result<IconImage, Box<dyn Error>> {
    let mut pixels = Pixmap::new(size, size).ok_or("invalid icon size")?;
    let scale = size as f32 / logo.size().width();
    resvg::render(logo, Transform::from_scale(scale, scale), &mut pixels.as_mut());
    Ok(IconImage::read_png(Cursor::new(pixels.encode_png()?))?)
}

fn render_on_tile(logo: &Tree, path: PathBuf) -> Result<(), Box<dyn Error>> {
    let tile = Tree::from_str(MACOS_TILE, &Options::default(), &Resolvers::default())?;
    let mut pixels = Pixmap::new(MACOS_SIZE, MACOS_SIZE).ok_or("invalid icon size")?;
    resvg::render(&tile, Transform::identity(), &mut pixels.as_mut());
    let size = MACOS_SIZE as f32;
    let margin = size * (1.0 - MACOS_LOGO) / 2.0;
    let scale = size * MACOS_LOGO / logo.size().width();
    let place = Transform::from_row(scale, 0.0, 0.0, scale, margin, margin);
    resvg::render(logo, place, &mut pixels.as_mut());
    pixels.save_png(path)?;
    Ok(())
}

/// `installer/build.ps1` also uses the icon file.
fn embed_icon(logo: &Tree, path: PathBuf) -> Result<(), Box<dyn Error>> {
    let mut icon = IconDir::new(ResourceType::Icon);
    for size in WINDOWS_SIZES {
        icon.add_entry(IconDirEntry::encode(&render(logo, size)?)?);
    }
    icon.write(File::create(&path)?)?;

    winresource::WindowsResource::new()
        .set_icon(path.to_str().ok_or("build path is not valid Unicode")?)
        .set("ProductName", "Alp")
        .set("FileDescription", "Alp")
        .set("LegalCopyright", "Copyright (C) 2026 PierrunoYT")
        .compile()?;
    Ok(())
}
