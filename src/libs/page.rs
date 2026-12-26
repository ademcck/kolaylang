//! `html` and `xml`. Both become the same tree, so that they are searched in the same way.
use crate::native::{New, Obj, Pairs, native};
use crate::runtime::die;
use ego_tree::{NodeId, NodeRef, iter::Edge};
use html5ever::{Attribute, LocalName, Namespace, QualName};
use scraper::{ElementRef, Html, Node, Selector, node};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

/// The program knows a node by its number in `ids`.
pub struct Page { html: Html, ids: Vec<NodeId>, numbers: HashMap<NodeId, i64>, xml: bool }
type Shared = Mutex<Page>;

impl Page {
    fn new(html: Html, xml: bool) -> Shared {
        // The root element comes first, it is the one 'parse' gives.
        let root = html.root_element().id();
        let ids: Vec<NodeId> = std::iter::once(root).chain(html.tree.root().descendants().filter(|n| n.id() != root && n.value().is_element()).map(|n| n.id())).collect();
        let numbers = ids.iter().enumerate().map(|(i, id)| (*id, i as i64)).collect();
        Mutex::new(Page { html, ids, numbers, xml })
    }
    fn at(&self, id: i64) -> ElementRef<'_> { self.html.tree.get(self.ids[id as usize]).and_then(ElementRef::wrap).expect("the number of an element") }
    fn number(&self, e: ElementRef) -> i64 { self.numbers[&e.id()] }
}
fn get<'a>(p: &'a Shared) -> MutexGuard<'a, Page> { p.lock().unwrap_or_else(|e| e.into_inner()) }

/// Runs `f` with the prepared selector. The last ones are kept, a loop uses the same one again and again.
fn with<T>(css: &str, f: impl FnOnce(&Selector) -> T) -> T {
    thread_local! { static SEEN: RefCell<HashMap<String, Selector>> = RefCell::new(HashMap::new()); }
    SEEN.with_borrow_mut(|s| {
        if s.len() >= 200 { s.clear(); }
        f(s.entry(css.into()).or_insert_with(|| {
            // The prefix of an xml name is part of the name here.
            let mut plain = String::new();
            for (i, c) in css.char_indices() {
                let before = css[..i].chars().next_back();
                if c == '|' && before.is_some_and(|c| c.is_alphanumeric()) && css[i + 1..].starts_with(char::is_alphabetic) { plain.push_str("\\:"); } else { plain.push(c); }
            }
            Selector::parse(&plain).unwrap_or_else(|_| die(&format!("program stopped: {css:?} is not a valid CSS selector"), 0))
        }))
    })
}

const HIDDEN: &[&str] = &["script", "style", "template", "noscript", "head"];
const INLINE: &[&str] = &["a", "abbr", "b", "bdi", "bdo", "cite", "code", "data", "del", "dfn", "em", "font", "i", "ins", "kbd", "label", "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr"];
/// Goes through the tree step by step, because a page from outside can be nested without end.
fn collect(top: NodeRef<Node>, clean: bool, xml: bool, out: &mut String) {
    let (blocks, mut hidden) = (clean && !xml, None);
    for edge in top.traverse() {
        let (Edge::Open(n) | Edge::Close(n)) = edge;
        let open = matches!(edge, Edge::Open(_));
        if hidden.is_some() { if !open && hidden == Some(n.id()) { hidden = None; } continue; }
        match n.value() {
            Node::Text(t) if open => out.push_str(t),
            Node::Element(e) if blocks && n != top => {
                if open && HIDDEN.contains(&e.name()) { hidden = Some(n.id()); }
                // The words of two blocks do not belong together.
                if !INLINE.contains(&e.name()) { out.push(' '); }
            }
            _ => {}
        }
    }
}
fn text(e: ElementRef, clean: bool, xml: bool) -> String {
    let mut out = String::new();
    collect(*e, clean, xml, &mut out);
    if clean { out.split_whitespace().collect::<Vec<_>>().join(" ") } else { out }
}

fn escape(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for c in t.chars() {
        match c { '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"), '"' => out.push_str("&quot;"), '\'' => out.push_str("&#39;"), c => out.push(c) }
    }
    out
}
fn xml_text(top: NodeRef<Node>, inside: bool, out: &mut String) {
    for edge in top.traverse() {
        match edge {
            Edge::Open(n) => match n.value() {
                Node::Text(t) => out.push_str(&escape(t)),
                Node::Element(e) if !(inside && n == top) => {
                    *out += &format!("<{}", e.name());
                    for (k, v) in e.attrs() { *out += &format!(" {k}=\"{}\"", escape(v)); }
                    out.push_str(if n.has_children() { ">" } else { "/>" });
                }
                _ => {}
            },
            Edge::Close(n) => if let Node::Element(e) = n.value() && n.has_children() && !(inside && n == top) { *out += &format!("</{}>", e.name()); },
        }
    }
}

fn read_xml(text: &str) -> Result<Html, String> {
    // The rules of old document types can make a small file grow without end, the reader has limits for that.
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}').trim_start(), options).map_err(|e| format!("xml: {e}"))?;
    let mut out = Html::new_document();
    let name = |n: roxmltree::Node, uri: Option<&str>, local: &str| {
        let prefix = uri.and_then(|u| n.lookup_prefix(u)).filter(|p| !p.is_empty());
        QualName::new(None, Namespace::from(""), LocalName::from(prefix.map_or(local.to_string(), |p| format!("{p}:{local}"))))
    };
    // Not a recursive function, because the depth of the data comes from outside.
    let mut todo = vec![(doc.root_element(), out.tree.root().id())];
    while let Some((n, parent)) = todo.pop() {
        let value = if n.is_element() {
            let attrs = n.attributes().map(|a| Attribute { name: name(n, a.namespace(), a.name()), value: a.value().into() }).collect();
            Node::Element(node::Element::new(name(n, n.tag_name().namespace(), n.tag_name().name()), attrs))
        } else if let Some(t) = n.text().filter(|_| n.is_text()) {
            Node::Text(node::Text { text: t.into() })
        } else { continue };
        let id = out.tree.get_mut(parent).unwrap().append(value).id();
        for c in n.children().rev() { todo.push((c, id)); }
    }
    Ok(out)
}

fn near(p: &Page, mut n: Option<NodeRef<Node>>, step: impl for<'a> Fn(NodeRef<'a, Node>) -> Option<NodeRef<'a, Node>>) -> Option<i64> {
    while let Some(x) = n {
        if let Some(e) = ElementRef::wrap(x) { return Some(p.number(e)); }
        n = step(x);
    }
    None
}

native! { table:
    fn html_parse(t: &str) -> New<Shared> { New(Page::new(Html::parse_document(t), false)) }
    fn xml_parse(t: &str) -> Result<New<Shared>, String> { read_xml(t).map(|h| New(Page::new(h, true))) }
    fn html_escape(t: &str) -> String { escape(t) }
    fn html_select(p: Obj<Shared>, id: i64, css: &str) -> Vec<i64> { let p = get(&p); with(css, |s| p.at(id).select(s).map(|e| p.number(e)).collect()) }
    fn html_first(p: Obj<Shared>, id: i64, css: &str) -> Option<i64> { let p = get(&p); with(css, |s| p.at(id).select(s).next().map(|e| p.number(e))) }
    fn html_fits(p: Obj<Shared>, id: i64, css: &str) -> bool { let p = get(&p); with(css, |s| s.matches(&p.at(id))) }
    fn html_closest(p: Obj<Shared>, id: i64, css: &str) -> Option<i64> { let p = get(&p); with(css, |s| p.at(id).ancestors().filter_map(ElementRef::wrap).find(|e| s.matches(e)).map(|e| p.number(e))) }
    fn html_text(p: Obj<Shared>, id: i64, clean: bool) -> String { let p = get(&p); text(p.at(id), clean, p.xml) }
    fn html_attr(p: Obj<Shared>, id: i64, name: &str) -> Option<String> { get(&p).at(id).attr(name).map(String::from) }
    fn html_attrs(p: Obj<Shared>, id: i64) -> Pairs { Pairs(get(&p).at(id).value().attrs().map(|(k, v)| (k.to_string(), v.to_string())).collect()) }
    fn html_name(p: Obj<Shared>, id: i64) -> String { get(&p).at(id).value().name().to_string() }
    fn html_markup(p: Obj<Shared>, id: i64, inside: bool) -> String {
        let p = get(&p);
        let e = p.at(id);
        if !p.xml { return if inside { e.inner_html() } else { e.html() }; }
        let mut out = String::new();
        xml_text(*e, inside, &mut out);
        out
    }
    fn html_near(p: Obj<Shared>, id: i64, what: i64) -> Option<i64> {
        let p = get(&p);
        let e = p.at(id);
        match what { 0 => near(&p, e.parent(), |n| n.parent()), 1 => near(&p, e.next_sibling(), |n| n.next_sibling()), _ => near(&p, e.prev_sibling(), |n| n.prev_sibling()) }
    }
    fn html_children(p: Obj<Shared>, id: i64) -> Vec<i64> { let p = get(&p); p.at(id).child_elements().map(|e| p.number(e)).collect() }
    fn html_links(p: Obj<Shared>, id: i64, base: &str) -> Vec<String> {
        let p = get(&p);
        let base = url::Url::parse(base).ok();
        // A page can say itself where its links start.
        let base = with("base[href]", |s| p.html.select(s).next().and_then(|e| e.attr("href")).and_then(|h| match &base { Some(b) => b.join(h).ok(), None => url::Url::parse(h).ok() })).or(base);
        let mut seen = HashSet::new();
        with("a[href]", |s| p.at(id).select(s).filter_map(|e| e.attr("href")).filter_map(|h| {
            let h = h.trim();
            match &base { Some(b) => b.join(h).ok().map(|mut u| { u.set_fragment(None); u.to_string() }), None => Some(h.to_string()) }
        }).filter(|h| !h.is_empty() && seen.insert(h.clone())).collect())
    }
    fn html_table(p: Obj<Shared>, id: i64) -> Vec<Vec<String>> {
        let p = get(&p);
        with("tr", |s| p.at(id).select(s).map(|r| r.child_elements().filter(|c| matches!(c.value().name(), "td" | "th")).map(|c| text(c, true, p.xml)).collect()).collect())
    }
}
