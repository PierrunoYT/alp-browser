// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Pictures of pages through the DevTools protocol of WebView2.

use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2};
use windows::core::{HSTRING, PCWSTR, w};
use wry::{WebView, WebViewExtWindows};

use crate::capture::{Part, Picture};

/// Larger pictures come out damaged, as they do not fit into one texture.
const MAX_SIDE: f64 = 16_384.0;

pub fn capture(
    tab: &WebView,
    part: Part,
    zoom: f64,
    done: impl FnOnce(Result<Picture, String>) + 'static,
) -> wry::Result<()> {
    let webview = tab.webview();
    let target = webview.clone();
    Ok(ask(&webview, w!("Page.getLayoutMetrics"), json!({}), move |metrics| {
        let metrics = match metrics {
            Ok(metrics) => metrics,
            Err(error) => return done(Err(error)),
        };
        let number = |object: &str, name: &str| metrics[object][name].as_f64().unwrap_or_default();
        let scale = number("layoutViewport", "clientWidth") / number("cssLayoutViewport", "clientWidth");
        let max = MAX_SIDE / if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        // The protocol measures from the corner of the whole page, and before the user has changed its size.
        let (left, top) = (number("cssVisualViewport", "pageX"), number("cssVisualViewport", "pageY"));
        let (x, y, width, height) = match part {
            Part::Visible => {
                let size = |name| number("cssLayoutViewport", name);
                (left, top, size("clientWidth"), size("clientHeight"))
            }
            Part::Area { x, y, width, height } => (left + x, top + y, width, height),
            Part::Whole => {
                let size = |name| number("cssContentSize", name).min(max);
                (0.0, 0.0, size("width"), size("height"))
            }
        };
        let [x, y, width, height] = [x, y, width, height].map(|number| number * zoom);
        let clip = json!({ "x": x, "y": y, "width": width, "height": height, "scale": 1 });
        let parameters = json!({ "format": "png", "clip": clip, "captureBeyondViewport": part == Part::Whole });
        let asked = ask(&target, w!("Page.captureScreenshot"), parameters, move |answer| {
            done(answer.and_then(|answer| {
                let data = answer["data"].as_str().filter(|data| !data.is_empty()).ok_or("the picture is empty")?;
                let content = BASE64_STANDARD.decode(data).map_err(|error| error.to_string())?;
                Ok(Picture { content, extension: "png" })
            }));
        });
        if let Err(error) = asked {
            eprintln!("alp: cannot capture a page: {error}");
        }
    })?)
}

/// Calls a method of the DevTools protocol. Unlike `call_devtools`, this also tells about errors.
pub fn ask(
    webview: &ICoreWebView2,
    method: PCWSTR,
    parameters: Value,
    done: impl FnOnce(Result<Value, String>) + 'static,
) -> windows::core::Result<()> {
    let completed = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, answer| {
        let result = result.map_err(|error| error.to_string());
        done(result.and_then(|()| serde_json::from_str(&answer).map_err(|error| error.to_string())));
        Ok(())
    }));
    unsafe { webview.CallDevToolsProtocolMethod(method, &HSTRING::from(parameters.to_string()), &completed) }
}
