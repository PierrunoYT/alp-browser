// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The filter lists in the format of WebKit, which compiles them and keeps the result.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    process::Command,
    rc::Rc,
};

use adblock::{
    Engine,
    content_blocking::{CbRule, CbType},
    lists::RuleTypes,
    request::Request,
};
use serde_json::json;
use tao::event_loop::EventLoopProxy;

use super::{RuleSet, profile_dir, remove_rules};
use crate::{
    TabId, UserEvent,
    blocker::{Blocker, ListText, belongs_to, parse_lists, site},
    boosts,
    engine::{self, PageScript},
    profile::{lock, replace_file},
};

/// How many rules WebKit accepts at once.
const MAX_RULES: usize = 150_000;
/// How the names of the rules start that hide elements.
const HIDING: &str = "hiding";
/// What the names of the rules contain that leave out the sites where the user allows ads.
const SHARED: &str = "-shared-";

/// What blocks ads in a page.
pub struct Filter {
    rules: Vec<Rules>,
    /// The sites that the shared rules leave out.
    allowed_sites: Vec<String>,
    /// Makes the scripts for pages, which WebKit knows nothing about.
    engine: Engine,
}

struct Rules {
    set: RuleSet,
    /// Whether these hide elements, rather than block requests.
    hiding: bool,
    /// Whether these leave out the sites where the user allows ads.
    shared: bool,
}

impl Filter {
    /// The compiled rules for the pages at these addresses. On Linux, a popup and the page that has opened it can
    /// only have the same.
    pub fn rules_for(&self, blocker: &Blocker, pages: &[String]) -> impl Iterator<Item = &RuleSet> {
        // Others, such as an empty popup, have no ads.
        let websites = pages.iter().filter(|page| site(page).is_some());
        let (active, allowed): (Vec<_>, Vec<_>) = websites.partition(|page| blocker.is_active_on(page));
        let shared = !allowed.is_empty();
        // After the user has allowed another site, WebKit takes some seconds to compile the rules without it.
        let blocks = !active.is_empty() && (!shared || self.allowed_sites == blocker.allowed_sites());
        // For the exceptions that `generic_hiding_exceptions` leaves out.
        let hides = blocks && !active.iter().any(|page| self.engine.url_cosmetic_resources(page).generichide);
        let is_wanted = move |rules: &&Rules| blocks && rules.shared == shared && (hides || !rules.hiding);
        self.rules.iter().filter(is_wanted).map(|rules| &rules.set)
    }
}

pub fn engine(filter: &Filter) -> &Engine {
    &filter.engine
}

/// What to do with a page that a tab is about to load.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    Show,
    /// Shows a notice in its place.
    Block,
    /// Loads this address instead, which lacks the parameters that only serve tracking.
    Clean(String),
}

/// The rules of WebKit cannot do this. They only cover what pages load.
pub fn judge_page(blocker: &Blocker, url: &str, method: &str) -> Verdict {
    let filter = blocker.filter.borrow();
    let Some(Filter { engine, .. }) = filter.as_ref().filter(|_| blocker.is_active_on(url)) else {
        return Verdict::Show;
    };
    let method = method.to_ascii_lowercase();
    let Ok(request) = Request::new(url, url, "document", &method) else { return Verdict::Show };
    let result = engine.check_network_request(&request);
    if result.should_block() {
        return Verdict::Block;
    }
    result.rewritten_url.filter(|clean| clean != url).map_or(Verdict::Show, Verdict::Clean)
}

/// Whether the user goes back (-1) or forward (1) to a page that is blocked, to go past it. Its notice would
/// become a new entry in the history, and nobody could go back past that. WebKit counts the entries from the
/// blocked page already. `is_shown` tells whether an entry is the page on screen, or `None` without an entry.
pub fn direction(is_shown: impl Fn(i32) -> Option<bool>) -> Option<i32> {
    let is_shown_towards = |step| (1..).map_while(|distance| is_shown(step * distance)).any(|shown| shown);
    [-1, 1].into_iter().find(|step| is_shown_towards(-step))
}

/// Makes a script with which a page opens the address itself. The site then still learns that the visit comes
/// from another one, and gets no more cookies than usual.
pub fn open_from_page(url: &str) -> String {
    format!("location.href = {}", engine::quote(url))
}

pub struct PreparedList {
    engine: Engine,
    /// The sites that the shared rules leave out.
    allowed_sites: Vec<String>,
    /// Changes with the lists and with Alp, whose next version may convert them differently.
    version: String,
    /// Missing if there are too many exceptions for WebKit.
    rules: Option<Vec<NamedRules>>,
}

/// Rules for WebKit to load or compile.
pub struct NamedRules {
    /// The name in the store of WebKit.
    pub name: String,
    /// Missing if WebKit has compiled these rules before.
    pub json: Option<String>,
}

pub fn prepare_list(lists: Vec<ListText>, allowed_sites: Vec<String>) -> PreparedList {
    let mut hasher = DefaultHasher::new();
    lists.hash(&mut hasher);
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    let version = format!("{:x}", hasher.finish());
    let compiled = version_file().and_then(|file| fs::read_to_string(file).ok()).unwrap_or_default();
    // Another running Alp may compile other rules into the same store.
    let mut rules = named_rules(&lists, &[], &format!("-{version}"), &compiled);
    // On the other systems, no pages share their rules.
    if cfg!(target_os = "linux") && !allowed_sites.is_empty() {
        allowed_sites.hash(&mut hasher);
        let shared = named_rules(&lists, &allowed_sites, &format!("{SHARED}{:x}", hasher.finish()), &compiled);
        rules = rules.zip(shared).map(|(rules, shared)| rules.into_iter().chain(shared).collect());
    }
    PreparedList { engine: engine::build(&lists), allowed_sites, version, rules }
}

/// The names of these rules end with `version` and the number of their part. `compiled` has the names of those that
/// WebKit has compiled before.
fn named_rules(
    lists: &[ListText],
    allowed_sites: &[String],
    version: &str,
    compiled: &str,
) -> Option<Vec<NamedRules>> {
    let is_wanted = |name: &&str| name.rsplit_once('-').is_some_and(|(name, _)| name.ends_with(version));
    let known: Vec<NamedRules> =
        compiled.lines().filter(is_wanted).map(|name| NamedRules { name: name.to_owned(), json: None }).collect();
    if !known.is_empty() {
        return Some(known);
    }
    let convert = |types, kind: &str| convert(lists, allowed_sites, types, &format!("{kind}{version}"), MAX_RULES);
    let mut rules = convert(RuleTypes::NetworkOnly, "blocking")?;
    rules.extend(convert(RuleTypes::CosmeticOnly, HIDING)?);
    Some(rules)
}

/// Splits the rules into as many parts as WebKit needs. Exceptions only work within a part, so each has all
/// of them. Returns `None` if they leave no room for other rules.
fn convert(
    lists: &[ListText],
    allowed_sites: &[String],
    types: RuleTypes,
    name: &str,
    max: usize,
) -> Option<Vec<NamedRules>> {
    let to_rules = |lists: &[ListText]| {
        let rules = parse_lists(lists, types, true).into_content_blocking();
        rules.expect("the lists are in debug mode").0
    };
    let rules = if types.loads_cosmetic_rules() {
        let mut rules = to_rules(&select(lists, |rule| !shows_elements(rule)));
        exempt_sites(&mut rules, to_rules(&select(lists, shows_elements)));
        rules
    } else {
        to_rules(&select(lists, |rule| !blocks_a_method(rule)))
    };
    let is_exception = |rule: &CbRule| matches!(rule.action.typ, CbType::IgnorePreviousRules);
    let (exceptions, rules): (Vec<_>, Vec<_>) = rules.into_iter().partition(is_exception);
    let mut sites = if types.loads_cosmetic_rules() { generic_hiding_exceptions(lists) } else { Vec::new() };
    // WebKit cannot read IPv6 addresses as domains.
    let (addresses, names): (Vec<_>, Vec<_>) = allowed_sites.iter().partition(|site| site.starts_with('['));
    // The star includes the subdomains.
    sites.extend(names.iter().map(|site| format!("*{site}")));
    let pages: Vec<String> = addresses
        .iter()
        .map(|site| format!("^https?://{}", site.replace('[', r"\[").replace(']', r"\]")))
        .collect();
    let last: Vec<serde_json::Value> = [("if-domain", sites), ("if-top-url", pages)]
        .into_iter()
        .filter(|(_, pages)| !pages.is_empty())
        .map(|(condition, pages)| {
            json!({
                "trigger": { "url-filter": ".*", condition: pages },
                "action": { "type": "ignore-previous-rules" },
            })
        })
        .collect();
    if rules.is_empty() {
        return Some(Vec::new());
    }
    let part = max.checked_sub(exceptions.len() + last.len()).filter(|part| *part > 0)?;
    let to_json = |(index, rules): (usize, &[CbRule])| {
        let rules: Vec<&CbRule> = rules.iter().chain(&exceptions).collect();
        let mut json = serde_json::to_string(&rules).expect("rules are serializable");
        for last in &last {
            json.truncate(json.len() - 1);
            json.push_str(&format!(",{last}]"));
        }
        NamedRules { name: format!("{name}-{index}"), json: Some(json) }
    };
    Some(rules.chunks(part).enumerate().map(to_json).collect())
}

fn select(lists: &[ListText], keep: impl Fn(&str) -> bool) -> Vec<ListText> {
    let select = |text: &str| text.lines().filter(|rule| keep(rule)).collect::<Vec<_>>().join("\n");
    lists.iter().map(|(text, trusted)| (select(text), *trusted)).collect()
}

/// Whether this is an exception such as `news.test#@#.ad`.
fn shows_elements(rule: &str) -> bool {
    rule.find('#').is_some_and(|mark| rule[mark..].starts_with("#@"))
}

/// Whether the rule only blocks requests with certain methods. WebKit cannot tell them apart and would block
/// all.
fn blocks_a_method(rule: &str) -> bool {
    !rule.starts_with("@@")
        && rule
            .rsplit_once('$')
            .is_some_and(|(_, options)| options.split(',').any(|option| option.starts_with("method=")))
}

/// Applies the exceptions from hiding elements. The `adblock` crate converts them to rules that hide the
/// elements on all other sites.
fn exempt_sites(rules: &mut Vec<CbRule>, exceptions: Vec<CbRule>) {
    let mut exempt: HashMap<String, Vec<String>> = HashMap::new();
    for CbRule { action, trigger } in exceptions {
        // Exceptions for all sites but some are not worth the effort.
        let (Some(selector), Some(sites)) = (action.selector, trigger.unless_domain) else { continue };
        exempt.entry(selector).or_default().extend(sites);
    }
    // A star at the start includes the subdomains.
    let name = |site: &str| site.trim_start_matches('*').to_owned();
    let overlap = |a: &str, b: &str| belongs_to(a, b) || belongs_to(b, a);
    rules.retain_mut(|rule| {
        let sites = rule.action.selector.as_ref().and_then(|selector| exempt.get(selector));
        let Some(sites) = sites else { return true };
        let Some(hosts) = &rule.trigger.if_domain else {
            rule.trigger.unless_domain.get_or_insert_default().extend(sites.iter().cloned());
            return true;
        };
        // WebKit takes no exceptions here, but the scripts of these sites have the same rules and do.
        !hosts.iter().any(|host| sites.iter().any(|site| overlap(&name(host), &name(site))))
    });
}

/// The sites that break if rules for all sites hide elements there. The rules for just these sites are also
/// in their scripts. The `adblock` crate does not convert these exceptions, and attaching other rules to a
/// tab comes too late for the page that is starting to load.
fn generic_hiding_exceptions(lists: &[ListText]) -> Vec<String> {
    let is_host = |host: &&str| {
        host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    };
    let rules = || lists.iter().flat_map(|(rules, _)| rules.lines()).filter(|rule| rule.starts_with("@@"));
    let cancelled: HashSet<&str> = rules().filter_map(|rule| rule.strip_suffix(",badfilter")).collect();
    let mut sites = Vec::new();
    for rule in rules().filter(|rule| !cancelled.contains(rule)) {
        let Some((address, options)) = rule[2..].rsplit_once('$') else { continue };
        let mut names = options.split(',');
        if !names.any(|option| matches!(option, "ghide" | "generichide")) || options.contains("badfilter") {
            continue;
        }
        let domains = options.split(',').find_map(|option| {
            option.strip_prefix("domain=").or_else(|| option.strip_prefix("from="))
        });
        let host = address.strip_prefix("||").and_then(|address| address.strip_suffix('^'));
        match (host, domains) {
            (Some(host), None) => sites.extend(Some(host).filter(is_host)),
            // A part of a site can be left out with `~`, but not here.
            (None, Some(domains)) if matches!(address, "" | "*") && !domains.contains('~') => {
                sites.extend(domains.split('|').filter(is_host));
            }
            _ => {}
        }
    }
    // The star includes the subdomains.
    sites.into_iter().map(|site| format!("*{}", site.to_ascii_lowercase())).collect()
}

/// Collects the rules, which WebKit loads or compiles one after the other.
pub struct Installation {
    blocker: Rc<Blocker>,
    proxy: EventLoopProxy<UserEvent>,
    allowed_sites: Vec<String>,
    version: String,
    names: Vec<String>,
    /// How many of the rules WebKit had compiled before.
    compiled: usize,
    rules: Vec<Rules>,
    missing: usize,
    failed: bool,
}

impl Installation {
    /// Also returns the rules to load or compile. Sends `UserEvent::FilterChanged` when all are there. Until
    /// then, the previous ones stay, but the new scripts can be used.
    pub fn new(
        blocker: &Rc<Blocker>,
        list: PreparedList,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> (Rc<RefCell<Self>>, Vec<NamedRules>) {
        let PreparedList { engine, allowed_sites, version, rules } = list;
        let previous = blocker.filter.borrow_mut().take();
        let (previous, previously_allowed) =
            previous.map(|filter| (filter.rules, filter.allowed_sites)).unwrap_or_default();
        *blocker.filter.borrow_mut() =
            Some(Filter { rules: previous, allowed_sites: previously_allowed, engine });
        blocker.installing.set(true);
        let failed = rules.is_none();
        if failed {
            eprintln!("alp: the filter lists have too many exceptions for WebKit");
        }
        let rules = rules.unwrap_or_default();
        let compiled = rules.iter().filter(|rules| rules.json.is_none()).count();
        let mut installation = Self {
            blocker: blocker.clone(),
            proxy: proxy.clone(),
            allowed_sites,
            version,
            names: rules.iter().map(|rules| rules.name.clone()).collect(),
            compiled,
            rules: Vec::new(),
            missing: rules.len(),
            failed,
        };
        if rules.is_empty() {
            installation.finish();
        }
        (Rc::new(RefCell::new(installation)), rules)
    }

    pub fn add(&mut self, name: &str, result: Result<RuleSet, String>) {
        match result {
            Ok(set) => {
                let (hiding, shared) = (name.starts_with(HIDING), name.contains(SHARED));
                self.rules.push(Rules { set, hiding, shared });
            }
            Err(error) => {
                eprintln!("alp: WebKit cannot use the filter lists: {error}");
                self.failed = true;
            }
        }
        self.missing -= 1;
        if self.missing == 0 {
            self.finish();
        }
    }

    fn finish(&mut self) {
        self.blocker.installing.set(false);
        if !self.failed {
            if let Some(filter) = &mut *self.blocker.filter.borrow_mut() {
                filter.rules = std::mem::take(&mut self.rules);
                filter.allowed_sites = std::mem::take(&mut self.allowed_sites);
            }
            remove_rules(&save_compiled(&self.version, &self.names));
        } else if self.compiled > 0 {
            // The compiled rules are gone or damaged, so make new ones.
            forget_compiled(&self.version);
            self.blocker.reload_list();
        }
        let failed = self.failed && self.compiled == 0;
        let _ = self.proxy.send_event(UserEvent::FilterChanged { failed });
    }
}

/// Records which lists WebKit has compiled, and the names of the rules. Returns the names from before that are
/// of no use anymore.
fn save_compiled(version: &str, names: &[String]) -> Vec<String> {
    let Some(file) = version_file() else { return Vec::new() };
    let content = [&[version.to_owned()], names].concat().join("\n");
    let saved = lock(&file).and_then(|_lock| {
        let before = fs::read_to_string(&file).unwrap_or_default();
        if before != content {
            replace_file(&file, content.as_bytes())?;
        }
        let before = before.lines().skip(1).map(str::to_owned);
        Ok(before.filter(|name| !names.contains(name)).collect())
    });
    saved.unwrap_or_else(|error| {
        eprintln!("alp: cannot save the version of the filter lists: {error}");
        Vec::new()
    })
}

/// Has these lists compiled again, unless another running Alp has replaced them already.
fn forget_compiled(version: &str) {
    let Some(file) = version_file() else { return };
    let forgotten = lock(&file).and_then(|_lock| {
        let is_current = fs::read_to_string(&file)?.lines().next() == Some(version);
        if is_current { replace_file(&file, b"") } else { Ok(()) }
    });
    if let Err(error) = forgotten {
        eprintln!("alp: cannot forget the compiled filter lists: {error}");
    }
}

fn version_file() -> Option<PathBuf> {
    Some(profile_dir()?.join("lists.compiled"))
}

/// The scripts of a tab. On Linux, tabs that pages have opened share them with the tabs of these pages.
#[derive(Default)]
pub struct Scripted {
    /// The addresses of the pages that they are for.
    pages: HashMap<TabId, String>,
    /// The keys of the scripts, for the pages and their frames.
    keys: HashSet<String>,
}

pub type TabScripts = Rc<RefCell<Scripted>>;

impl Scripted {
    pub fn is_for(&self, tab: TabId, page: &str) -> bool {
        self.pages.get(&tab).is_some_and(|current| current == page)
    }

    /// Forgets all scripts, as the tab goes to another page. Returns the pages that need theirs now.
    pub fn start(&mut self, tab: TabId, page: &str) -> Vec<String> {
        self.pages.insert(tab, page.to_owned());
        self.keys.clear();
        self.pages.values().cloned().collect()
    }

    /// Forgets a tab. Returns the pages of the others.
    #[cfg(target_os = "linux")]
    pub fn close(&mut self, tab: TabId) -> Vec<String> {
        self.pages.remove(&tab);
        self.pages.values().cloned().collect()
    }
}

/// The scripts for the page or frame at this address that the tab does not have yet. They must be added
/// before the address loads.
pub fn new_scripts(blocker: &Blocker, scripts: &TabScripts, page: &str, url: &str) -> Vec<PageScript> {
    let filter = blocker.filter.borrow();
    let keys = &mut scripts.borrow_mut().keys;
    let mut scripts = Vec::new();
    if let Some(Filter { engine, .. }) = filter.as_ref().filter(|_| blocker.is_active_on(page)) {
        scripts = engine::policy_scripts(engine, page, url);
        scripts.retain(|script| !keys.contains(&script.key));
        if engine::site_key(url).is_some_and(|key| !keys.contains(&key)) {
            scripts.extend(engine::site_script(engine, url));
        }
    }
    if page == url && boosts::key(url).is_some_and(|key| !keys.contains(&key)) {
        scripts.extend(blocker.boosts.script(url));
    }
    keys.extend(scripts.iter().map(|script| script.key.clone()));
    scripts
}

pub fn curl() -> Command {
    Command::new("curl")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(rules: &NamedRules) -> Vec<String> {
        let rules: Vec<serde_json::Value> = serde_json::from_str(rules.json.as_ref().unwrap()).unwrap();
        rules.iter().map(|rule| rule["action"]["type"].as_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn converts_blocking_and_hiding_apart() {
        let lists = [("||ads.test^$third-party\n@@||ads.test/fine.js\n##.ad\nnews.test#@#.ad".to_owned(), false)];
        let blocking = convert(&lists, &[], RuleTypes::NetworkOnly, "blocking", MAX_RULES).unwrap();
        let blocking = kinds(&blocking[0]);
        assert!(blocking.iter().any(|kind| kind == "block"), "{blocking:?}");
        assert!(blocking.iter().any(|kind| kind == "ignore-previous-rules"), "{blocking:?}");
        let hiding = convert(&lists, &[], RuleTypes::CosmeticOnly, HIDING, MAX_RULES).unwrap();
        assert!(kinds(&hiding[0]).iter().all(|kind| kind != "block"));
        assert!(convert(&lists[..0], &[], RuleTypes::NetworkOnly, "blocking", MAX_RULES).unwrap().is_empty());
    }

    #[test]
    fn keeps_compiled_rules_when_the_user_allows_another_site() {
        let lists = [("||ads.test^\n##.ad\n@@||a.test^$generichide".to_owned(), false)];
        let names = |rules: &[NamedRules]| rules.iter().map(|rules| rules.name.clone()).collect::<Vec<_>>();
        let own = named_rules(&lists, &[], "-1", "").unwrap();
        let allowed = ["b.test".to_owned(), "[::1]".to_owned()];
        let shared = named_rules(&lists, &allowed, &format!("{SHARED}2"), "").unwrap();
        assert_eq!(names(&shared), ["blocking-shared-2-0", "hiding-shared-2-0"]);
        for (rules, sites) in shared.iter().zip([r#"["*b.test"]"#, r#"["*a.test","*b.test"]"#]) {
            // The exception must be the last rule, as it only works on those before.
            assert_eq!(kinds(rules).last().unwrap(), "ignore-previous-rules");
            let json = rules.json.as_ref().unwrap();
            assert!(json.contains(&format!(r#""if-domain":{sites}"#)));
            assert!(json.contains(r#""if-top-url":["^https?://\\[::1\\]"]"#));
        }

        let compiled = [&["1".to_owned()], &*names(&own), &*names(&shared)].concat().join("\n");
        let is_known = |version: &str, expected: &[NamedRules]| {
            let rules = named_rules(&lists, &allowed, version, &compiled).unwrap();
            assert_eq!(names(&rules), names(expected));
            rules.iter().all(|rules| rules.json.is_none())
        };
        assert!(is_known("-1", &own) && is_known(&format!("{SHARED}2"), &shared));
        let changed = named_rules(&lists, &allowed, &format!("{SHARED}3"), &compiled).unwrap();
        assert!(changed.iter().all(|rules| rules.json.is_some()));
    }

    #[test]
    fn exceptions_hide_nothing_on_other_sites() {
        let rules = "##.ad\nnews.test#@#.ad\nnews.test#@#.banner\nshop.test##.shop\nshop.test#@#.shop\n\
                     a.test##.part\nx.a.test#@#.part\nb.test##.part\n~c.test##.keep";
        let lists = [(rules.to_owned(), false)];
        let hiding = convert(&lists, &[], RuleTypes::CosmeticOnly, HIDING, MAX_RULES).unwrap();
        let rules: Vec<serde_json::Value> = serde_json::from_str(hiding[0].json.as_ref().unwrap()).unwrap();
        let mut rules: Vec<String> = rules
            .iter()
            .map(|rule| {
                let trigger = &rule["trigger"];
                let selector = rule["action"]["selector"].as_str().unwrap();
                format!("{selector} if {} unless {}", trigger["if-domain"], trigger["unless-domain"])
            })
            .collect();
        rules.sort();
        assert_eq!(
            rules,
            [
                r#".ad if null unless ["*news.test"]"#,
                r#".keep if null unless ["*c.test"]"#,
                r#".part if ["*b.test"] unless null"#,
            ]
        );
    }

    #[test]
    fn leaves_rules_for_a_method_to_alp() {
        let rules = "||a.test^$xhr,method=post\n@@||b.test^$xhr,method=get\n||c.test^$xhr";
        let lists = [(rules.to_owned(), false)];
        let blocking = convert(&lists, &[], RuleTypes::NetworkOnly, "blocking", MAX_RULES).unwrap();
        let kinds = kinds(&blocking[0]);
        assert_eq!(kinds.iter().filter(|kind| *kind == "block").count(), 1, "{kinds:?}");
        assert!(!blocking[0].json.as_ref().unwrap().contains("a\\\\.test"));
    }

    #[test]
    fn exempts_sites_from_generic_hiding() {
        let rules = "##.ad\n@@||A.test^$generichide\n@@*$ghide,domain=b.test|d.*\n@@||e.test/x$ghide\n\
                     @@||f.test^$script\n@@||g.test^$elemhide\n@@*$ghide,domain=h.test|~x.h.test\n\
                     @@||i.test^$generichide\n@@||i.test^$generichide,badfilter";
        let lists = [(rules.to_owned(), false)];
        assert_eq!(generic_hiding_exceptions(&lists), ["*a.test", "*b.test"]);
        let hiding = convert(&lists, &[], RuleTypes::CosmeticOnly, HIDING, MAX_RULES).unwrap();
        assert_eq!(kinds(&hiding[0]), ["css-display-none", "ignore-previous-rules"]);
        assert!(hiding[0].json.as_ref().unwrap().contains(r#""if-domain":["*a.test","*b.test"]"#));
    }

    #[test]
    fn judges_pages_unless_the_site_is_allowed() {
        let folder = std::env::temp_dir().join(format!("alp-judge-{}", std::process::id()));
        let blocker = Blocker::open(&folder);
        let judge_page = |blocker: &Blocker, url: &str| super::judge_page(blocker, url, "GET");
        let bad = "https://bad.test/";
        assert_eq!(judge_page(&blocker, bad), Verdict::Show);

        let rules = "||ads.test^$third-party\n||bad.test^$document\n||shop.test^$removeparam=utm\n\
                     ||form.test^$document,method=get";
        let engine = engine::build(&[(rules.to_owned(), false)]);
        *blocker.filter.borrow_mut() = Some(Filter { rules: Vec::new(), allowed_sites: Vec::new(), engine });
        assert_eq!(judge_page(&blocker, bad), Verdict::Block);
        assert_eq!(judge_page(&blocker, "https://form.test/"), Verdict::Block);
        assert_eq!(super::judge_page(&blocker, "https://form.test/", "POST"), Verdict::Show);
        // This rule only covers what other sites load.
        assert_eq!(judge_page(&blocker, "https://ads.test/"), Verdict::Show);
        let clean = |url: &str| Verdict::Clean(url.to_owned());
        assert_eq!(judge_page(&blocker, "https://shop.test/?a=1&utm=2"), clean("https://shop.test/?a=1"));
        assert_eq!(judge_page(&blocker, "https://shop.test/?utm=2&a=1#x"), clean("https://shop.test/?a=1#x"));
        assert_eq!(judge_page(&blocker, "https://shop.test/?a=1"), Verdict::Show);
        assert_eq!(blocker.clean("https://shop.test/?utm=2&b=%2f&a").as_deref(), Some("https://shop.test/?b=%2f&a"));
        assert_eq!(blocker.clean("https://news.test/?utm=2"), None);

        blocker.allow(bad).unwrap();
        assert_eq!(judge_page(&blocker, bad), Verdict::Show);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn goes_past_blocked_pages_in_the_direction_of_the_user() {
        let from = |shown: i32, blocked: i32| {
            direction(|index| (0..5).contains(&(blocked + index)).then_some(blocked + index == shown))
        };
        assert_eq!((from(3, 2), from(4, 1)), (Some(-1), Some(-1)));
        assert_eq!((from(1, 2), from(0, 3)), (Some(1), Some(1)));
        assert_eq!((from(2, 2), from(9, 2)), (None, None));
    }

    #[test]
    fn repeats_exceptions_in_every_part() {
        let rules: String = (0..20).map(|index| format!("||ads{index}.test^$script,third-party\n")).collect();
        let lists = [(format!("{rules}@@||ads1.test/fine.js$script\n"), false)];
        let parts = convert(&lists, &[], RuleTypes::NetworkOnly, "blocking", 10).unwrap();
        assert!(parts.len() > 2);
        assert!(convert(&lists, &[], RuleTypes::NetworkOnly, "blocking", 1).is_none(), "nothing fits");
        for part in &parts {
            let kinds = kinds(part);
            assert!(kinds.len() <= 10 && kinds.last().unwrap() == "ignore-previous-rules", "{kinds:?}");
        }
    }
}
