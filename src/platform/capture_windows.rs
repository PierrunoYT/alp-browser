// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Pictures of pages through the DevTools protocol of WebView2.

use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::json;
use windows::core::w;
use wry::{WebView, WebViewExtWindows};

use super::requests::ask;
use crate::capture::{Part, Picture};

/// Larger pictures come out damaged, as they do not fit into one texture. Longer pages get smaller.
const MAX_SIDE: f64 = 16_384.0;

pub fn capture(
    tab: &WebView,
    part: Part,
    zoom: f64,
    done: impl FnOnce(Result<Picture, String>) + 'static,
) -> wry::Result<()> {
    let webview = tab.webview();
    let target = webview.clone();
    ask(&webview, w!("Page.getLayoutMetrics"), json!({}), move |metrics| {
        let metrics = match metrics {
            Ok(metrics) => metrics,
            Err(error) => return done(Err(error.to_string())),
        };
        let number = |object: &str, name: &str| metrics[object][name].as_f64().unwrap_or_default();
        let density = number("layoutViewport", "clientWidth") / number("cssLayoutViewport", "clientWidth");
        let density = if density.is_finite() && density > 0.0 { density } else { 1.0 };
        // The protocol measures from the corner of the whole page, and before the user has changed its size.
        let (left, top) = (number("cssVisualViewport", "pageX"), number("cssVisualViewport", "pageY"));
        let visible = |name| number("cssLayoutViewport", name);
        let (x, y, width, height) = match part {
            Part::Visible => (left, top, visible("clientWidth"), visible("clientHeight")),
            Part::Area { x, y, width, height } => {
                let (x, y) = (x.min(visible("clientWidth")), y.min(visible("clientHeight")));
                let (across, down) = (visible("clientWidth") - x, visible("clientHeight") - y);
                (left + x, top + y, width.min(across), height.min(down))
            }
            Part::Whole => (0.0, 0.0, number("cssContentSize", "width"), number("cssContentSize", "height")),
        };
        let scale = (MAX_SIDE / (width.max(height) * density)).min(1.0);
        let [x, y, width, height] = [x, y, width, height].map(|number| number * zoom);
        let clip = json!({ "x": x, "y": y, "width": width, "height": height, "scale": scale });
        let parameters = json!({ "format": "png", "clip": clip, "captureBeyondViewport": part == Part::Whole });
        ask(&target, w!("Page.captureScreenshot"), parameters, move |answer| {
            done(answer.map_err(|error| error.to_string()).and_then(|answer| {
                let data = answer["data"].as_str().filter(|data| !data.is_empty()).ok_or("the picture is empty")?;
                let content = BASE64_STANDARD.decode(data).map_err(|error| error.to_string())?;
                Ok(Picture { content, extension: "png" })
            }));
        });
    });
    Ok(())
}
