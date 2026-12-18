//! The sugar the surface allows and the rest of the compiler does not need.
//!
//! A parameter written `impl Show` says the caller picks the type and the
//! function is told only what it must stand behind. That is a bounded
//! parameter, which the language already has, so the spelling is turned into
//! that shape before any name is resolved. The new parameter borrows the name
//! of the value it holds: a message about it then reads as the line the program
//! wrote.

use crate::{Decl, FnDecl, Ident, Program, Type, TypeParam};

impl Program {
    /// Every function in the program, however deep its module, is left holding
    /// the parameters it asked for in its own list.
    pub fn name_the_anonymous(&mut self) {
        for decl in &mut self.decls {
            decl.name_the_anonymous();
        }
    }
}

impl Decl {
    fn name_the_anonymous(&mut self) {
        match self {
            Decl::Fn(function) => function.name_the_anonymous(),
            Decl::Trait(definition) => {
                for method in &mut definition.methods {
                    method.name_the_anonymous();
                }
            }
            Decl::Impl(block) => {
                for method in &mut block.methods {
                    method.name_the_anonymous();
                }
            }
            Decl::Namespace(module) => {
                for decl in &mut module.decls {
                    decl.name_the_anonymous();
                }
            }
            _ => {}
        }
    }
}

impl FnDecl {
    fn name_the_anonymous(&mut self) {
        let mut written: Vec<String> = self
            .type_params
            .iter()
            .map(|param| param.name.name.clone())
            .collect();
        for index in 0..self.params.len() {
            let (bounds, span) = match &self.params[index].ty {
                Type::ImplTrait { bounds, span } => (bounds.clone(), *span),
                _ => continue,
            };
            let value = self.params[index].name.name.clone();
            let named = borrowed(&value, &written);
            written.push(named.clone());
            self.type_params.push(TypeParam {
                name: Ident::new(&named, span),
                is_const: false,
                ty: None,
                bounds,
                span,
            });
            self.params[index].ty = Type::Named {
                name: named,
                args: Vec::new(),
                span,
            };
        }
    }
}

/// A name for a type the program did not name. The value's own name is the one
/// a reader has already seen; a function that asks twice for the same shape has
/// to be told twice, so a number settles it.
fn borrowed(value: &str, taken: &[String]) -> String {
    if !taken.iter().any(|name| name == value) {
        return value.to_string();
    }
    let mut number = 2;
    loop {
        let named = format!("{value}{number}");
        if !taken.iter().any(|name| name == &named) {
            return named;
        }
        number += 1;
    }
}
