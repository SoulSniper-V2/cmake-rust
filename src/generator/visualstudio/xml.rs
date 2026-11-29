//! Indentation/escaping semantics of cmVisualStudio10TargetGenerator::Elem.

#[allow(dead_code, reason = "used by the Visual Studio project writer")]
pub fn escape_attr(value: &str) -> String {
    escape_xml(value)
        .replace('"', "&quot;")
        .replace('\n', "&#10;")
}

#[allow(dead_code, reason = "used by the Visual Studio project writer")]
pub fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[allow(dead_code, reason = "used by the Visual Studio project writer")]
pub struct Elem<'a> {
    out: &'a mut String,
    indent: usize,
    tag: String,
    has_elements: bool,
    has_content: bool,
}

#[allow(dead_code, reason = "used by the Visual Studio project writer")]
impl<'a> Elem<'a> {
    pub fn new(out: &'a mut String, tag: &str) -> Elem<'a> {
        Self::start(out, 0, tag)
    }

    pub fn child(&mut self, tag: &str) -> Elem<'_> {
        self.set_has_elements();
        Elem::start(self.out, self.indent + 1, tag)
    }

    fn start(out: &'a mut String, indent: usize, tag: &str) -> Elem<'a> {
        out.push('\n');
        out.push_str(&" ".repeat(indent * 2));
        out.push('<');
        out.push_str(tag);
        Elem {
            out,
            indent,
            tag: tag.to_owned(),
            has_elements: false,
            has_content: false,
        }
    }

    pub fn set_has_elements(&mut self) {
        if !self.has_elements {
            self.out.push('>');
            self.has_elements = true;
        }
    }

    pub fn attribute(&mut self, name: &str, value: impl AsRef<str>) -> &mut Self {
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        self.out.push_str(&escape_attr(value.as_ref()));
        self.out.push('"');
        self
    }

    pub fn content(&mut self, value: impl AsRef<str>) {
        if !self.has_content {
            self.out.push('>');
            self.has_content = true;
        }
        self.out.push_str(&escape_xml(value.as_ref()));
    }

    pub fn element(&mut self, tag: &str, value: impl AsRef<str>) {
        let mut child = self.child(tag);
        child.content(value);
    }

    pub fn platform_config_tag(&mut self, tag: &str, condition: &str, value: &str) {
        let mut child = self.child(tag);
        child.attribute("Condition", condition);
        child.content(value);
    }
}

impl Drop for Elem<'_> {
    fn drop(&mut self) {
        if self.tag.is_empty() {
            return;
        }
        if self.has_elements {
            self.out.push('\n');
            self.out.push_str(&" ".repeat(self.indent * 2));
            self.out.push_str("</");
            self.out.push_str(&self.tag);
            self.out.push('>');
        } else if self.has_content {
            self.out.push_str("</");
            self.out.push_str(&self.tag);
            self.out.push('>');
        } else {
            self.out.push_str(" />");
        }
    }
}
