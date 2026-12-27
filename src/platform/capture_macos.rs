// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Pictures of pages from WKWebView. It only has whole pages as a PDF.

use std::cell::Cell;

use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_foundation::{NSData, NSDictionary, NSError, NSPoint, NSRect, NSSize};
use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};
use wry::{WebView, WebViewExtMacOS};

use crate::capture::{Part, Picture};

pub fn capture(
    tab: &WebView,
    part: Part,
    zoom: f64,
    done: impl FnOnce(Result<Picture, String>) + 'static,
) -> wry::Result<()> {
    let mtm = MainThreadMarker::new().ok_or(wry::Error::NotMainThread)?;
    let webview: Retained<WKWebView> = Retained::into_super(tab.webview());
    // WebKit calls the block once.
    let done = Cell::new(Some(done));
    let finish = move |picture| {
        if let Some(done) = done.take() {
            done(picture);
        }
    };
    if part == Part::Whole {
        let finished = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
            let content = unsafe { data.as_ref() }.map(NSData::to_vec);
            finish(content.map(|content| Picture { content, extension: "pdf" }).ok_or_else(|| describe(error)));
        });
        unsafe { webview.createPDFWithConfiguration_completionHandler(None, &finished) };
        return Ok(());
    }
    let configuration = unsafe { WKSnapshotConfiguration::new(mtm) };
    if let Part::Area { x, y, width, height } = part {
        let origin = NSPoint::new(x * zoom, y * zoom);
        unsafe { configuration.setRect(NSRect::new(origin, NSSize::new(width * zoom, height * zoom))) };
    }
    let finished = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let content = unsafe { image.as_ref() }.and_then(png);
        finish(content.map(|content| Picture { content, extension: "png" }).ok_or_else(|| describe(error)));
    });
    unsafe { webview.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &finished) };
    Ok(())
}

fn png(image: &NSImage) -> Option<Vec<u8>> {
    let bitmap = NSBitmapImageRep::imageRepWithData(&*image.TIFFRepresentation()?)?;
    let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(data.to_vec())
}

fn describe(error: *mut NSError) -> String {
    match unsafe { error.as_ref() } {
        Some(error) => error.localizedDescription().to_string(),
        None => "the picture is empty".to_owned(),
    }
}
