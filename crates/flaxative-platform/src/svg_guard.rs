//! The checks a server's SVG passes before anything draws it (#1531).
//!
//! SVG images from a server (Twemoji from the static host, or any body sent as
//! `image/svg+xml` or that looks like an SVG) reach the UI as `LoadedImage::Svg` and are drawn
//! by iced's `svg` widget, which parses them with usvg's default options: an `<image>` (or
//! `<feImage>`) whose `href` is a path is read from the local disk, an embedded `data:` picture
//! is decoded whatever its size, and `<use>` copies what it names however often it is nested.
//! iced takes no parse options, so the source is checked here, where the image cache makes a
//! `LoadedImage::Svg` (its memory, network and disk tiers alike), and a source that fails is
//! refused, never rewritten: what passes is drawn byte for byte as the server sent it.
//!
//! [`check`] accepts a document only when:
//!
//! - it is at most [`MAX_SVG_BYTES`] of UTF-8 XML without a DTD (no entities) and without
//!   processing instructions (no `xml-stylesheet`);
//! - its root is an SVG `<svg>` element, and every element is one of the drawing elements of
//!   [`ALLOWED`] in the SVG namespace: no `<image>`, `<script>`, `<foreignObject>`, `<style>`,
//!   `<text>` (no fonts), filters or patterns;
//! - every reference stays in the document: an `href` (any namespace) is a `#fragment`, and
//!   every `url(...)` in an attribute (`fill`, `clip-path`, `style`, ...) is `url(#...)`;
//! - it is at most [`MAX_DEPTH`] elements deep, and with every reference counted as a copy of
//!   what it names (as `<use>` is drawn), at most [`MAX_NODES`] elements, without a reference
//!   loop;
//! - its declared size (`width`, `height`, `viewBox`) is finite and at most [`MAX_SIDE`] on
//!   each side.
//!
//! The flag banners' art, the client's own, is held to the same kind of limits by its own
//! parse options (`flaxative_ui::widgets::flag_banner::raster`).

use std::collections::HashMap;

use resvg::usvg::roxmltree::{Document, Node, NodeId, NodeType, ParsingOptions};

/// The largest SVG source accepted (the largest Twemoji, a flag, is about 52 KB).
pub const MAX_SVG_BYTES: usize = 256 * 1024;
/// The deepest element nesting accepted (Twemoji nest at most a few levels).
pub const MAX_DEPTH: usize = 64;
/// The most elements a document may draw, every reference counted as a copy of its target.
pub const MAX_NODES: usize = 16_384;
/// The largest declared side (`width`, `height`, the `viewBox`'s), in CSS pixels. Twemoji
/// declare a 36 x 36 `viewBox`.
pub const MAX_SIDE: f64 = 4096.0;
/// The most XML nodes (elements, text, comments) the parser reads before giving up.
const MAX_XML_NODES: u32 = 65_536;
/// The deepest the count of [`MAX_NODES`] may recurse (elements and references together).
const MAX_WALK: usize = 512;

const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// The elements a server's SVG may hold: shapes, groups, clipping, masks and gradients.
pub const ALLOWED: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "circle",
    "ellipse",
    "rect",
    "line",
    "polyline",
    "polygon",
    "clipPath",
    "mask",
    "linearGradient",
    "radialGradient",
    "stop",
    "title",
    "desc",
];

/// Why an SVG was refused. The texts are fixed: none repeats the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SvgRefusal {
    #[error("SVG source is larger than {MAX_SVG_BYTES} bytes")]
    TooLarge,
    #[error("SVG source is not UTF-8 text")]
    NotText,
    #[error("SVG source is not well-formed XML without a DTD")]
    Malformed,
    #[error("the document's root is not an SVG element")]
    NotSvg,
    #[error("the SVG holds a processing instruction")]
    ProcessingInstruction,
    #[error("the SVG holds an element that is not a plain drawing element")]
    Element,
    #[error("the SVG refers to something outside the document")]
    ExternalReference,
    #[error("the SVG nests elements deeper than {MAX_DEPTH}")]
    TooDeep,
    #[error("the SVG draws more than {MAX_NODES} elements")]
    TooManyNodes,
    #[error("the SVG refers to itself in a loop")]
    ReferenceLoop,
    #[error("the SVG declares a size that is not finite or above {MAX_SIDE}")]
    Size,
}

/// Whether `bytes` is an SVG source safe to hand to usvg's default options (module docs).
///
/// # Errors
///
/// The first rule the source breaks.
pub fn check(bytes: &[u8]) -> Result<(), SvgRefusal> {
    if bytes.len() > MAX_SVG_BYTES {
        return Err(SvgRefusal::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| SvgRefusal::NotText)?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
    };
    let document =
        Document::parse_with_options(text, options).map_err(|_| SvgRefusal::Malformed)?;
    let root = document.root_element();
    if !is_svg_element(root, "svg") {
        return Err(SvgRefusal::NotSvg);
    }
    check_nodes(root)?;
    check_size(root)?;
    count_drawn(&document)
}

fn is_svg_element(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some(SVG_NS)
        && node.tag_name().name() == name
}

/// Every node under (and around) `root`: the kinds, elements, references and depth.
fn check_nodes(root: Node<'_, '_>) -> Result<(), SvgRefusal> {
    // Processing instructions outside the root element too (`xml-stylesheet` comes before it).
    if root
        .document()
        .root()
        .descendants()
        .any(|node| node.node_type() == NodeType::PI)
    {
        return Err(SvgRefusal::ProcessingInstruction);
    }
    let mut stack = vec![(root, 0_usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth >= MAX_DEPTH {
            return Err(SvgRefusal::TooDeep);
        }
        if !ALLOWED.iter().any(|name| is_svg_element(node, name)) {
            return Err(SvgRefusal::Element);
        }
        for attribute in node.attributes() {
            let value = attribute.value();
            if attribute.name() == "href" && !value.trim_start().starts_with('#') {
                return Err(SvgRefusal::ExternalReference);
            }
            if url_targets(value).any(|target| target.is_none()) {
                return Err(SvgRefusal::ExternalReference);
            }
        }
        stack.extend(
            node.children()
                .filter(Node::is_element)
                .map(|child| (child, depth + 1)),
        );
    }
    Ok(())
}

/// The targets of every `url(...)` in `value` (ASCII case ignored): `Some(id)` for
/// `url(#id)` (quoted or not), `None` for anything else.
fn url_targets(value: &str) -> impl Iterator<Item = Option<&str>> {
    let lower = value.to_ascii_lowercase();
    let starts: Vec<usize> = lower.match_indices("url(").map(|(at, _)| at + 4).collect();
    starts.into_iter().map(move |start| {
        let rest = value[start..].trim_start();
        let rest = rest.strip_prefix(['"', '\'']).unwrap_or(rest).trim_start();
        let id = rest.strip_prefix('#')?;
        let end = id
            .find(|c: char| c == ')' || c == '"' || c == '\'' || c.is_whitespace())
            .unwrap_or(id.len());
        Some(&id[..end])
    })
}

/// The ids an element refers to: its `href`s and its `url(#...)`s.
fn references<'a>(node: Node<'a, '_>) -> impl Iterator<Item = &'a str> {
    node.attributes().flat_map(|attribute| {
        let value = attribute.value();
        let href = (attribute.name() == "href")
            .then(|| value.trim().strip_prefix('#'))
            .flatten();
        href.into_iter().chain(url_targets(value).flatten())
    })
}

/// The root's declared size: `width` and `height` (lengths) and the `viewBox`'s sides.
fn check_size(root: Node<'_, '_>) -> Result<(), SvgRefusal> {
    let ok = |side: f64| side.is_finite() && side <= MAX_SIDE;
    for name in ["width", "height"] {
        if let Some(value) = root.attribute(name)
            && let Some(side) = length(value)
            && !ok(side)
        {
            return Err(SvgRefusal::Size);
        }
    }
    if let Some(view_box) = root.attribute("viewBox") {
        let numbers: Vec<f64> = view_box
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .map(|part| part.parse::<f64>().unwrap_or(f64::NAN))
            .collect();
        if numbers.iter().any(|number| !number.is_finite())
            || numbers.get(2).is_some_and(|width| !ok(*width))
            || numbers.get(3).is_some_and(|height| !ok(*height))
        {
            return Err(SvgRefusal::Size);
        }
    }
    Ok(())
}

/// A length attribute in CSS pixels; `None` for a percentage (relative to the view, not a
/// size of its own). A length that does not parse is infinite (refused).
fn length(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.ends_with('%') {
        return None;
    }
    let units: [(&str, f64); 9] = [
        ("px", 1.0),
        ("in", 96.0),
        ("cm", 96.0 / 2.54),
        ("mm", 96.0 / 25.4),
        ("pt", 4.0 / 3.0),
        ("pc", 16.0),
        ("em", 16.0),
        ("ex", 8.0),
        ("", 1.0),
    ];
    let (number, scale) = units
        .iter()
        .find_map(|(unit, scale)| {
            value
                .strip_suffix(unit)
                .and_then(|number| number.trim_end().parse::<f64>().ok())
                .map(|number| (number, *scale))
        })
        .unwrap_or((f64::INFINITY, 1.0));
    Some((number * scale).abs())
}

/// How many elements the document draws with every reference counted as a copy of its
/// target, at most [`MAX_NODES`]; a loop of references is refused.
fn count_drawn(document: &Document<'_>) -> Result<(), SvgRefusal> {
    let mut ids = HashMap::new();
    for node in document.descendants().filter(Node::is_element) {
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node.id());
        }
    }
    let mut walk = Walk {
        document,
        ids,
        counted: HashMap::new(),
    };
    walk.count(document.root_element().id(), 0).map(|_| ())
}

struct Walk<'d, 'input> {
    document: &'d Document<'input>,
    ids: HashMap<&'d str, NodeId>,
    /// `Some(count)` once counted, `None` while being counted (a loop when met again).
    counted: HashMap<NodeId, Option<usize>>,
}

impl Walk<'_, '_> {
    fn count(&mut self, id: NodeId, depth: usize) -> Result<usize, SvgRefusal> {
        match self.counted.get(&id) {
            Some(Some(count)) => return Ok(*count),
            Some(None) => return Err(SvgRefusal::ReferenceLoop),
            None => {}
        }
        if depth >= MAX_WALK {
            return Err(SvgRefusal::TooDeep);
        }
        self.counted.insert(id, None);
        let Some(node) = self.document.get_node(id) else {
            return Ok(0);
        };
        let targets: Vec<NodeId> = node
            .children()
            .filter(Node::is_element)
            .map(|child| child.id())
            .chain(
                references(node)
                    .filter_map(|target| self.ids.get(target).copied())
                    .collect::<Vec<_>>(),
            )
            .collect();
        let mut total = 1_usize;
        for target in targets {
            total = total.saturating_add(self.count(target, depth + 1)?);
            if total > MAX_NODES {
                return Err(SvgRefusal::TooManyNodes);
            }
        }
        self.counted.insert(id, Some(total));
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 36 36">{body}</svg>"#
        )
    }

    fn refusal(source: &str) -> Option<SvgRefusal> {
        check(source.as_bytes()).err()
    }

    #[test]
    fn plain_drawings_pass() {
        assert_eq!(
            refusal(&svg(r##"<circle fill="#FFCC4D" cx="18" cy="18" r="18"/>"##)),
            None
        );
        let clipped = svg(
            r##"<defs><clipPath id="a"><path d="M0 0h36v36H0z"/></clipPath></defs><g clip-path="url(#a)"><rect width="36" height="36" fill="#000"/></g><use href="#b"/><path id="b" style="fill: url( '#a' )" d="M1 1h2v2z"/>"##,
        );
        assert_eq!(refusal(&clipped), None);
        let sized = r#"<?xml version="1.0" encoding="UTF-8"?><svg xmlns="http://www.w3.org/2000/svg" width="64px" height="100%" viewBox="0,0,64,64"><path d="M0 0h1v1z"/></svg>"#;
        assert_eq!(refusal(sized), None);
    }

    #[test]
    fn a_picture_by_path_or_data_url_is_refused() {
        for body in [
            r#"<image width="36" height="36" href="/dev/zero"/>"#,
            r#"<image width="36" height="36" xlink:href="file:///etc/passwd"/>"#,
            r#"<image width="36" height="36" href="data:image/png;base64,iVBORw0KGgo="/>"#,
            r##"<image width="36" height="36" href="#a"/>"##,
            r#"<filter id="f"><feImage href="/dev/zero"/></filter>"#,
        ] {
            assert_eq!(refusal(&svg(body)), Some(SvgRefusal::Element), "{body}");
        }
    }

    #[test]
    fn an_outside_reference_is_refused() {
        for body in [
            r#"<use href="other.svg#a"/>"#,
            r#"<use xlink:href="/tmp/fifo#a"/>"#,
            r#"<use href=" file:///dev/zero"/>"#,
            r#"<path d="M0 0h1v1z" fill="url(/dev/zero)"/>"#,
            r#"<path d="M0 0h1v1z" style="fill:URL( 'http://example.invalid/a.svg#g' )"/>"#,
            r##"<path d="M0 0h1v1z" style="fill:url(#a); stroke:url(b.svg#c)"/>"##,
            r#"<linearGradient id="g" href="https://example.invalid/g.svg#g"/>"#,
        ] {
            assert_eq!(
                refusal(&svg(body)),
                Some(SvgRefusal::ExternalReference),
                "{body}"
            );
        }
    }

    #[test]
    fn scripts_foreign_content_styles_and_text_are_refused() {
        for body in [
            "<script>alert(1)</script>",
            r#"<foreignObject width="10" height="10"><div xmlns="http://www.w3.org/1999/xhtml">x</div></foreignObject>"#,
            "<style>@import url(file:///etc/passwd);</style>",
            "<text>hello</text>",
            r#"<pattern id="p" width="1" height="1"/>"#,
            r#"<x:path xmlns:x="urn:not-svg" d="M0 0"/>"#,
        ] {
            assert_eq!(refusal(&svg(body)), Some(SvgRefusal::Element), "{body}");
        }
        let stylesheet = format!(
            "<?xml-stylesheet href=\"file:///etc/passwd\"?>{}",
            svg(r#"<path d="M0 0h1v1z"/>"#)
        );
        assert_eq!(
            refusal(&stylesheet),
            Some(SvgRefusal::ProcessingInstruction)
        );
    }

    #[test]
    fn entities_and_malformed_or_foreign_documents_are_refused() {
        let laughs = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;"><!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;">]><svg xmlns="http://www.w3.org/2000/svg"><title>&c;</title></svg>"#;
        assert_eq!(refusal(laughs), Some(SvgRefusal::Malformed));
        assert_eq!(refusal("<svg"), Some(SvgRefusal::Malformed));
        assert_eq!(check(b"<svg \xff/>"), Err(SvgRefusal::NotText));
        assert_eq!(
            refusal(r#"<svg viewBox="0 0 1 1"><path d="M0 0"/></svg>"#),
            Some(SvgRefusal::NotSvg)
        );
        assert_eq!(
            refusal(r#"<html xmlns="http://www.w3.org/2000/svg"/>"#),
            Some(SvgRefusal::NotSvg)
        );
        let mut large = svg("");
        large.insert_str(large.len() - 6, &" ".repeat(MAX_SVG_BYTES));
        assert_eq!(refusal(&large), Some(SvgRefusal::TooLarge));
    }

    #[test]
    fn nested_uses_that_multiply_are_refused() {
        // Ten levels of ten copies each: 10^10 elements drawn from a few hundred bytes.
        let mut body = String::from(r#"<defs><path id="l0" d="M0 0h1v1z"/>"#);
        for level in 1..=10 {
            body.push_str(&format!(r#"<g id="l{level}">"#));
            for _ in 0..10 {
                body.push_str(&format!(r##"<use href="#l{}"/>"##, level - 1));
            }
            body.push_str("</g>");
        }
        body.push_str(r##"</defs><use href="#l10"/>"##);
        assert_eq!(refusal(&svg(&body)), Some(SvgRefusal::TooManyNodes));

        // Three levels are a thousand: drawn.
        let mut small = String::from(r#"<defs><path id="l0" d="M0 0h1v1z"/>"#);
        for level in 1..=3 {
            small.push_str(&format!(r#"<g id="l{level}">"#));
            for _ in 0..10 {
                small.push_str(&format!(r##"<use href="#l{}"/>"##, level - 1));
            }
            small.push_str("</g>");
        }
        small.push_str(r##"</defs><use href="#l3"/>"##);
        assert_eq!(refusal(&svg(&small)), None);
    }

    #[test]
    fn reference_loops_and_deep_nesting_are_refused() {
        assert_eq!(
            refusal(&svg(r##"<g id="a"><use href="#a"/></g>"##)),
            Some(SvgRefusal::ReferenceLoop)
        );
        assert_eq!(
            refusal(&svg(
                r##"<g id="a"><use href="#b"/></g><g id="b"><path d="M0 0" clip-path="url(#a)"/></g>"##
            )),
            Some(SvgRefusal::ReferenceLoop)
        );
        let deep = format!("{}{}", "<g>".repeat(MAX_DEPTH), "</g>".repeat(MAX_DEPTH));
        assert_eq!(refusal(&svg(&deep)), Some(SvgRefusal::TooDeep));
        let shallow = format!(
            "{}{}",
            "<g>".repeat(MAX_DEPTH - 2),
            "</g>".repeat(MAX_DEPTH - 2)
        );
        assert_eq!(refusal(&svg(&shallow)), None);
        // A long chain of references, each one element: deeper than the walk allows.
        // (Each link names the next, so the first is counted through all of them.)
        let mut chain = String::new();
        for link in 0..MAX_WALK {
            chain.push_str(&format!(r##"<use id="c{link}" href="#c{}"/>"##, link + 1));
        }
        chain.push_str(&format!(r#"<path id="c{MAX_WALK}" d="M0 0"/>"#));
        assert_eq!(refusal(&svg(&chain)), Some(SvgRefusal::TooDeep));
    }

    #[test]
    fn huge_or_broken_sizes_are_refused() {
        for root in [
            r#"width="100000000" height="36""#,
            r#"width="36" height="1e30""#,
            r#"width="50in""#,
            r#"width="NaN""#,
            r#"width="huge""#,
            r#"viewBox="0 0 100000000 36""#,
            r#"viewBox="0 0 36 inf""#,
            r#"viewBox="0 0 36 x""#,
        ] {
            let source = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" {root}><path d="M0 0h1v1z"/></svg>"#
            );
            assert_eq!(refusal(&source), Some(SvgRefusal::Size), "{root}");
        }
    }

    #[test]
    fn url_targets_reads_each_url() {
        let targets: Vec<Option<&str>> =
            url_targets(r##"fill:url(#a);stroke:URL( "#b" );x:url(c)"##).collect();
        assert_eq!(targets, vec![Some("a"), Some("b"), None]);
    }
}
