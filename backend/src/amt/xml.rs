//! Minimal namespace-aware XML tree for WS-Man responses.
//! Intel AMT responses are small, so a DOM-like tree is simpler and safer than
//! streaming. Elements keep their namespace URI so they can be re-serialised for Put.

use quick_xml::NsReader;
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Element {
    pub ns: String,
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    pub fn new(ns: &str, name: &str) -> Self {
        Element {
            ns: ns.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    /// First direct child with this local name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn child_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.children.iter_mut().find(|c| c.name == name)
    }

    /// All direct children with this local name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Depth-first search for the first descendant (or self) with this local name.
    pub fn find(&self, name: &str) -> Option<&Element> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(name))
    }

    /// Text of a direct child, trimmed.
    pub fn text_of(&self, name: &str) -> Option<&str> {
        self.child(name).map(|c| c.text.trim())
    }

    pub fn u32_of(&self, name: &str) -> Option<u32> {
        self.text_of(name)?.parse().ok()
    }

    pub fn bool_of(&self, name: &str) -> Option<bool> {
        match self.text_of(name)? {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Set the text of a direct child; returns false if the child does not exist.
    pub fn set_text(&mut self, name: &str, value: &str) -> bool {
        match self.child_mut(name) {
            Some(c) => {
                c.text = value.to_string();
                true
            }
            None => false,
        }
    }

    pub fn remove_children(&mut self, name: &str) {
        self.children.retain(|c| c.name != name);
    }

    /// Serialise with explicit xmlns on every element whose namespace differs from its parent.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, "");
        out
    }

    fn write(&self, out: &mut String, parent_ns: &str) {
        out.push('<');
        out.push_str(&self.name);
        if self.ns != parent_ns {
            out.push_str(" xmlns=\"");
            out.push_str(&escape(&self.ns));
            out.push('"');
        }
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            out.push_str(&escape(v));
            out.push('"');
        }
        out.push('>');
        if self.children.is_empty() {
            out.push_str(&escape(&self.text));
        } else {
            for c in &self.children {
                c.write(out, &self.ns);
            }
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c => o.push(c),
        }
    }
    o
}

pub fn parse(xml: &str) -> Result<Element, String> {
    let mut reader = NsReader::from_str(xml);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;

    fn make(
        reader: &NsReader<&[u8]>,
        e: &quick_xml::events::BytesStart,
    ) -> Result<Element, String> {
        let (res, local) = reader.resolver().resolve_element(e.name());
        let ns = match res {
            ResolveResult::Bound(ns) => ns.as_ref().to_string(),
            _ => String::new(),
        };
        let mut el = Element {
            ns,
            name: local.as_ref().to_string(),
            ..Default::default()
        };
        for a in e.attributes().flatten() {
            let key = a.key.local_name().as_ref().to_string();
            if a.key.as_ref().starts_with("xmlns") {
                continue;
            }
            let val = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|e| e.to_string())?
                .into_owned();
            el.attrs.push((key, val));
        }
        Ok(el)
    }

    loop {
        match reader
            .read_event()
            .map_err(|e| format!("XML inválido: {e}"))?
        {
            Event::Start(e) => {
                let el = make(&reader, &e)?;
                stack.push(el);
            }
            Event::Empty(e) => {
                let el = make(&reader, &e)?;
                match stack.last_mut() {
                    Some(p) => p.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&unescape(&t.into_inner()));
                }
            }
            Event::GeneralRef(r) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text
                        .push_str(&unescape(&format!("&{};", r.into_inner())));
                }
            }
            Event::CData(t) => {
                if let Some(cur) = stack.last_mut() {
                    cur.text.push_str(&t.into_inner());
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("XML desbalanceado")?;
                match stack.last_mut() {
                    Some(p) => p.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    root.ok_or_else(|| "XML vacío".to_string())
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let ent = &tail[1..end];
        let rep = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16)
                .ok()
                .and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match rep {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_namespaces_and_roundtrips() {
        let x = r#"<a:Env xmlns:a="urn:a" xmlns:g="urn:g"><a:Body><g:Thing><g:X>1 &amp; 2</g:X><g:Y/></g:Thing></a:Body></a:Env>"#;
        let e = parse(x).unwrap();
        let t = e.find("Thing").unwrap();
        assert_eq!(t.ns, "urn:g");
        assert_eq!(t.text_of("X"), Some("1 & 2"));
        assert!(t.child("Y").is_some());
        let s = t.to_xml();
        assert_eq!(s, r#"<Thing xmlns="urn:g"><X>1 &amp; 2</X><Y></Y></Thing>"#);
        assert_eq!(parse(&s).unwrap(), *t);
    }
}
