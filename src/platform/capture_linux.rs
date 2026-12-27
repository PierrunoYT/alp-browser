// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Pictures of pages from WebKitGTK.

use gtk::{cairo, gdk, gio, prelude::*};
use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
use wry::{WebView, WebViewExtUnix};

use crate::capture::{Part, Picture};

pub fn capture(
    tab: &WebView,
    part: Part,
    zoom: f64,
    done: impl FnOnce(Result<Picture, String>) + 'static,
) -> wry::Result<()> {
    let webview = tab.webview();
    let visible = (webview.allocated_width(), webview.allocated_height());
    let region = if part == Part::Whole { SnapshotRegion::FullDocument } else { SnapshotRegion::Visible };
    webview.snapshot(region, SnapshotOptions::NONE, gio::Cancellable::NONE, move |surface| {
        let picture = surface.map_err(|error| error.to_string()).and_then(|surface| {
            let area = match part {
                Part::Visible => (0, 0, visible.0, visible.1),
                Part::Area { x, y, width, height } => {
                    let pixels = |number: f64| (number * zoom).round() as i32;
                    let (x, y) = (pixels(x).min(visible.0 - 1), pixels(y).min(visible.1 - 1));
                    (x, y, pixels(width).clamp(1, visible.0 - x), pixels(height).clamp(1, visible.1 - y))
                }
                Part::Whole => {
                    let image = cairo::ImageSurface::try_from(surface.clone()).map_err(|_| "this is no picture")?;
                    let (across, down) = image.device_scale();
                    (0, 0, (f64::from(image.width()) / across) as i32, (f64::from(image.height()) / down) as i32)
                }
            };
            let pixels = gdk::pixbuf_get_from_surface(&surface, area.0, area.1, area.2, area.3);
            let content = pixels.ok_or("the picture is empty")?.save_to_bufferv("png", &[]);
            Ok(Picture { content: content.map_err(|error| error.to_string())?, extension: "png" })
        });
        done(picture);
    });
    Ok(())
}
