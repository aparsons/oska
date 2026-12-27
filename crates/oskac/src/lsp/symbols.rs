// SPDX-License-Identifier: Apache-2.0
//! The symbols of a file: its functions, types, traits, impls and tests,
//! with the methods, variants and fields inside them. Read from the file's
//! own syntax tree, so it answers for a file the checker has not seen and
//! never waits on a check.

use oska_check::position::type_text;
use oska_syntax::ast::{Fields, Item, ItemKind, Module, StrPart};
use oska_syntax::Span;

/// An LSP `SymbolKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SymbolKind {
    Class = 5,
    Method = 6,
    Field = 8,
    Enum = 10,
    Interface = 11,
    Function = 12,
    Constant = 14,
    EnumMember = 22,
    Struct = 23,
}

/// One symbol and the symbols inside it.
#[derive(Debug, Clone)]
pub(super) struct Symbol {
    pub(super) name: String,
    pub(super) kind: SymbolKind,
    /// The whole declaration.
    pub(super) span: Span,
    /// The name, which an editor selects.
    pub(super) name_span: Span,
    pub(super) children: Vec<Symbol>,
}

/// The symbols of `text`, or none when it does not parse.
pub(super) fn of_text(text: &str) -> Vec<Symbol> {
    match oska_syntax::parse_module(text) {
        Ok(module) => of_module(&module),
        Err(_) => Vec::new(),
    }
}

fn of_module(module: &Module) -> Vec<Symbol> {
    module.items.iter().filter_map(item).collect()
}

fn item(item: &Item) -> Option<Symbol> {
    let whole = item.span;
    Some(match &item.kind {
        ItemKind::Fn(f) => Symbol {
            name: f.name.name.clone(),
            kind: SymbolKind::Function,
            span: whole,
            name_span: f.name.span,
            children: Vec::new(),
        },
        ItemKind::Const(c) => Symbol {
            name: c.name.name.clone(),
            kind: SymbolKind::Constant,
            span: whole,
            name_span: c.name.span,
            children: Vec::new(),
        },
        ItemKind::Struct(s) => Symbol {
            name: s.name.name.clone(),
            kind: SymbolKind::Struct,
            span: whole,
            name_span: s.name.span,
            children: fields(&s.fields),
        },
        ItemKind::Enum(e) => Symbol {
            name: e.name.name.clone(),
            kind: SymbolKind::Enum,
            span: whole,
            name_span: e.name.span,
            children: e
                .variants
                .iter()
                .map(|v| Symbol {
                    name: v.name.name.clone(),
                    kind: SymbolKind::EnumMember,
                    span: v.span,
                    name_span: v.name.span,
                    children: fields(&v.fields),
                })
                .collect(),
        },
        ItemKind::Trait(t) => Symbol {
            name: t.name.name.clone(),
            kind: SymbolKind::Interface,
            span: whole,
            name_span: t.name.span,
            children: methods(&t.methods),
        },
        ItemKind::Impl(i) => {
            let target = type_text(&i.target);
            let name = match &i.trait_ref {
                Some(t) => format!("impl {} for {target}", type_text(t)),
                None => format!("impl {target}"),
            };
            Symbol {
                name,
                kind: SymbolKind::Class,
                span: whole,
                name_span: i.target.span,
                children: methods(&i.methods),
            }
        }
        ItemKind::Test(t) => {
            let name = match &t.name.kind {
                oska_syntax::ast::ExprKind::Str(parts) => parts
                    .iter()
                    .filter_map(|p| match p {
                        StrPart::Text { value, .. } => Some(value.as_str()),
                        StrPart::Hole { .. } => None,
                    })
                    .collect::<String>(),
                _ => String::new(),
            };
            Symbol {
                name: format!("test {name:?}"),
                kind: SymbolKind::Function,
                span: whole,
                name_span: t.name.span,
                children: Vec::new(),
            }
        }
        ItemKind::Use(_) | ItemKind::Error => return None,
    })
}

fn methods(items: &[Item]) -> Vec<Symbol> {
    items
        .iter()
        .filter_map(item)
        .map(|mut symbol| {
            if symbol.kind == SymbolKind::Function {
                symbol.kind = SymbolKind::Method;
            }
            symbol
        })
        .collect()
}

fn fields(fields: &Fields) -> Vec<Symbol> {
    let list = match fields {
        Fields::Named(list) | Fields::Positional(list) => list,
        Fields::Unit => return Vec::new(),
    };
    list.iter()
        .filter_map(|f| {
            let name = f.name.as_ref()?;
            Some(Symbol {
                name: name.name.clone(),
                kind: SymbolKind::Field,
                span: f.span,
                name_span: name.span,
                children: Vec::new(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_functions_types_traits_and_methods() {
        let text = "fn main() {}\n\nstruct P {\n    x: Int,\n}\n\nenum E {\n    A,\n    B(Int),\n}\n\ntrait T {\n    fn t(self) -> Int\n}\n\nimpl P {\n    fn go(self) {}\n}\n\ntest \"works\" {}\n";
        let symbols = of_text(text);
        let names: Vec<(&str, SymbolKind)> =
            symbols.iter().map(|s| (s.name.as_str(), s.kind)).collect();
        assert_eq!(
            names,
            [
                ("main", SymbolKind::Function),
                ("P", SymbolKind::Struct),
                ("E", SymbolKind::Enum),
                ("T", SymbolKind::Interface),
                ("impl P", SymbolKind::Class),
                ("test \"works\"", SymbolKind::Function),
            ]
        );
        assert_eq!(symbols[1].children[0].name, "x");
        assert_eq!(symbols[2].children.len(), 2);
        assert_eq!(symbols[3].children[0].kind, SymbolKind::Method);
        assert_eq!(symbols[4].children[0].name, "go");
        let p = &symbols[1];
        assert_eq!(&text[p.name_span.start..p.name_span.end], "P");
    }

    #[test]
    fn a_file_that_does_not_parse_has_no_symbols() {
        assert!(of_text("fn (").is_empty());
    }
}
