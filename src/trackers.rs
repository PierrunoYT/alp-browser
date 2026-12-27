// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Leaving out the parts of an address that only serve tracking, when the user copies it.

use std::borrow::Cow;

use crate::App;

/// Parameters that mean the same on every website: which advertisement, mail or person a visit comes from.
const NAMES: &[&str] = &[
    // Advertisements of Google, Meta, Microsoft, Yandex, X, TikTok, LinkedIn, Pinterest and others.
    "fbclid", "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "gad_source", "gad_campaignid", "srsltid", "msclkid", "yclid",
    "ysclid", "twclid", "ttclid", "li_fat_id", "epik", "rb_clickid", "wickedid", "_openstat",
    // The visitor, from one site to the next.
    "_ga", "_gl", "igshid", "mibextid", "spm_id_from", "vd_source",
    // Newsletters.
    "mc_cid", "mc_eid", "mkt_tok", "vero_id", "vero_conv", "_hsenc", "_hsmi", "__hssc", "__hstc", "__hsfp", "hsctatracking",
    "oly_anon_id", "oly_enc_id", "ml_subscriber", "ml_subscriber_hash", "_kx", "_bhlid",
    // Campaigns in Matomo, which was called Piwik.
    "pk_campaign", "pk_kwd", "pk_keyword", "pk_source", "pk_medium", "pk_content", "pk_cid", "piwik_campaign", "piwik_kwd",
];

/// How the names of other such parameters start.
const STARTS: &[&str] = &["utm_", "mtm_", "pd_rd_", "pf_rd_"];

/// Parameters that only track on these websites, and may be needed on others.
const OF_SITES: &[(&[&str], &[&str])] = &[
    (&["youtube.com", "youtu.be"], &["si", "pp", "feature"]),
    (&["spotify.com"], &["si"]),
    (&["instagram.com"], &["igsh"]),
    (&["tiktok.com"], &["_r", "_t", "is_from_webapp", "sender_device"]),
    (&["reddit.com"], &["share_id", "rdt"]),
    (&["linkedin.com"], &["trk", "trackingid", "lipi", "rcm"]),
    (&["x.com", "twitter.com"], &["ref_src", "ref_url"]),
];

/// Whether this parameter, a name with or without a value, only serves tracking on the website.
fn tracks(parameter: &str, host: &str) -> bool {
    let name = parameter.split('=').next().unwrap_or_default();
    // Any of its letters may be written like `%75`.
    let (name, _) = url::form_urlencoded::parse(name.as_bytes()).next().unwrap_or_default();
    let is = |known: &&str| known.eq_ignore_ascii_case(&name);
    let starts = |start: &&str| name.get(..start.len()).is_some_and(|begin| begin.eq_ignore_ascii_case(start));
    let is_here = |site: &&str| host.strip_suffix(*site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
    NAMES.iter().any(is)
        || STARTS.iter().any(starts)
        || OF_SITES.iter().any(|(sites, names)| names.iter().any(is) && sites.iter().any(is_here))
}

/// Leaves the parts out that only serve tracking. The rest stays as it is, to the byte. `by_rules` does this by the
/// lists of the ad blocker, and gets the address without its fragment.
fn clean<'a>(url: &'a str, by_rules: impl FnOnce(&str) -> Option<String>) -> Cow<'a, str> {
    let page = &url[..url.find('#').unwrap_or(url.len())];
    let is_website = url::Url::parse(url).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
    let Some(address) = is_website.filter(|_| page.contains('?')) else { return url.into() };
    let ruled = by_rules(page);
    let cleaner = ruled.as_deref().unwrap_or(page);
    let host = address.host_str().unwrap_or_default();
    let query = cleaner.split_once('?');
    let is_tracked = query.is_some_and(|(_, query)| query.split('&').any(|parameter| tracks(parameter, host)));
    if ruled.is_none() && !is_tracked {
        return url.into();
    }
    let mut result = String::with_capacity(url.len());
    match query {
        Some((start, query)) if is_tracked => {
            result += start;
            let mut separator = '?';
            for parameter in query.split('&').filter(|parameter| !tracks(parameter, host)) {
                result.push(separator);
                result += parameter;
                separator = '&';
            }
        }
        _ => result += cleaner,
    }
    result += &url[page.len()..];
    result.into()
}

impl App {
    /// The address as the user wants to copy it.
    pub fn to_copy<'a>(&self, url: &'a str) -> Cow<'a, str> {
        if !self.settings.get().copy_without_trackers {
            return url.into();
        }
        clean(url, |page| self.factory.blocker.clean(page))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(url: &str, expected: &str) {
        assert_eq!(clean(url, |_| None), expected, "{url}");
    }

    #[test]
    fn leaves_out_what_only_tracks() {
        for (url, expected) in [
            ("https://a.test/?utm_source=x&utm_medium=mail", "https://a.test/"),
            ("https://a.test/b?id=5&utm_source=x", "https://a.test/b?id=5"),
            ("https://a.test/b?utm_source=x&id=5#part", "https://a.test/b?id=5#part"),
            ("https://a.test/b?fbclid=IwAR0-_x#top", "https://a.test/b#top"),
            ("http://a.test:8080/?a=1&GCLID=2&b=3", "http://a.test:8080/?a=1&b=3"),
            ("https://a.test/?UTM_Campaign=x&q=1", "https://a.test/?q=1"),
            ("https://a.test/?msclkid&mc_eid=&a", "https://a.test/?a"),
            ("https://a.test/?%75tm_source=x&%69d=7&gcli%64=1", "https://a.test/?%69d=7"),
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&si=abc&t=42", "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42"),
            ("https://youtu.be/dQw4w9WgXcQ?si=abc", "https://youtu.be/dQw4w9WgXcQ"),
            ("https://open.spotify.com/track/1?si=abc&nd=1", "https://open.spotify.com/track/1?nd=1"),
            ("https://www.instagram.com/p/1/?igsh=abc", "https://www.instagram.com/p/1/"),
            ("https://x.com/a/status/1?ref_src=twsrc", "https://x.com/a/status/1"),
            ("https://shop.test/dp/1?pd_rd_w=a&pf_rd_p=b&th=1", "https://shop.test/dp/1?th=1"),
        ] {
            check(url, expected);
        }
    }

    #[test]
    fn keeps_the_rest_to_the_byte() {
        for (url, expected) in [
            ("https://a.test/?b=%20+%2f&a=1&&fbclid=1&c==&d=ä", "https://a.test/?b=%20+%2f&a=1&&c==&d=ä"),
            ("https://A.test/x?z=1&utm_id=2&z=1#?utm_id=2&a", "https://A.test/x?z=1&z=1#?utm_id=2&a"),
            ("https://a.test/?q=a?b&utm_term=c", "https://a.test/?q=a?b"),
            ("https://a.test/?next=https://b.test/?utm_source%3Dx&gclid=1", "https://a.test/?next=https://b.test/?utm_source%3Dx"),
        ] {
            check(url, expected);
        }
    }

    #[test]
    fn touches_nothing_else() {
        for url in [
            "https://a.test/",
            "https://a.test/?",
            "https://a.test/?&",
            "https://a.test/utm_source=x",
            "https://a.test/#/page?utm_source=x",
            "https://a.test/?si=metric&feature=5&igsh=1&share_id=2",
            "https://notyoutube.com/?si=1",
            "https://youtube.com.evil.test/?si=1",
            "https://a.test/?utm=1&source=2&ref=3&id=4&my_utm_source=5",
            "https://a.test/?ü=1",
            "file:///a.html?utm_source=x",
            "view-source:https://a.test/?utm_source=x",
            "about:blank?utm_source=x",
            "not an address?utm_source=x",
            "",
        ] {
            assert!(matches!(clean(url, |_| None), Cow::Borrowed(same) if same == url), "{url}");
        }
    }

    #[test]
    fn follows_the_rules_of_the_lists_first() {
        let by_rules = |page: &str| {
            assert!(!page.contains('#'), "{page}");
            page.contains("from=").then(|| page.replace("&from=x", ""))
        };
        assert_eq!(clean("https://a.test/?a=1&from=x&gclid=2#b", by_rules), "https://a.test/?a=1#b");
        assert_eq!(clean("https://a.test/?a=1&from=x#b", by_rules), "https://a.test/?a=1#b");
        assert_eq!(clean("https://a.test/?a=1&gclid=2", by_rules), "https://a.test/?a=1");
        assert_eq!(clean("https://a.test/?from=x", |_| Some("https://a.test/".into())), "https://a.test/");
    }
}
