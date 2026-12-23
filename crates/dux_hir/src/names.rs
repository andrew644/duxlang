//! The argument names a call wrote, and the parameters they answer to.

use dux_ast::{Expr, FnDecl};
use dux_diag::{code, Diagnostic};

/// The names a function wrote its parameters with, ready for the check. A call
/// that reached no declaration — a value being called, a built-in word — has
/// none, and the caller says so in its own words.
pub(crate) fn parameter_names(function: Option<&FnDecl>) -> Vec<&str> {
    let Some(function) = function else {
        return Vec::new();
    };
    function
        .params
        .iter()
        .map(|param| param.name.name.as_str())
        .collect()
}

/// An argument written with a name says which parameter it stands for, and it
/// must stand where that parameter was written: the names match, and the order
/// stays the one the function was written in. The resolver and the checker each
/// reach a callee's parameters in their own way, so both ask here.
pub(crate) fn argument_names(written: &str, named: &[&str], args: &[Expr]) -> Vec<Diagnostic> {
    let listed = named
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut stood = 0;
    let mut given: Vec<&str> = Vec::new();
    let mut said = Vec::new();
    for arg in args {
        let Expr::NamedArg { name, .. } = arg else {
            stood += 1;
            continue;
        };
        let here = stood;
        stood += 1;
        // An argument past the last parameter is the arity complaint's to
        // place, and it says where that is; the name adds nothing.
        let Some(wanted) = named.get(here) else {
            break;
        };
        let asked = name.name.as_str();
        if *wanted == asked {
            given.push(asked);
            continue;
        }
        let at = named.iter().position(|param| *param == asked);
        let diagnostic = if given.contains(&asked) {
            Diagnostic::error(
                code::ARGUMENT_NAME,
                format!("`{written}` already took `{asked}` as an argument"),
            )
            .with_span(name.span)
            .with_label("given once already")
            .with_help("one argument stands for each parameter")
        } else if let Some(at) = at {
            let behind = match here.cmp(&at) {
                std::cmp::Ordering::Less => format!(", after `{wanted}`"),
                _ => format!(", before `{wanted}`"),
            };
            Diagnostic::error(
                code::ARGUMENT_NAME,
                format!("`{asked}` is not the parameter written here"),
            )
            .with_span(name.span)
            .with_label(format!("`{asked}` stands for parameter #{}{behind}", at + 1))
            .with_help(format!(
                "`{written}` wrote its parameters {listed}, so write the arguments in that order, or leave the names off"
            ))
        } else if named.is_empty() {
            Diagnostic::error(
                code::ARGUMENT_NAME,
                format!("`{written}` takes no arguments"),
            )
            .with_span(name.span)
            .with_label("there is nothing here to name")
            .with_help("leave the name off the argument")
        } else {
            Diagnostic::error(
                code::ARGUMENT_NAME,
                format!("`{written}` has no parameter `{asked}`"),
            )
            .with_span(name.span)
            .with_label("no parameter of this call is named this")
            .with_help(format!(
                "the parameters are {listed}, so leave the name off, or write the one this argument stands for"
            ))
        };
        said.push(diagnostic);
    }
    said
}

/// A call whose callee has no parameters to name — a value being called, a
/// built-in word, a variant's constructor — cannot read a name on an argument.
pub(crate) fn nothing_to_name(written: &str, args: &[Expr]) -> Vec<Diagnostic> {
    let mut said = Vec::new();
    for arg in args {
        let Expr::NamedArg { name, .. } = arg else {
            continue;
        };
        said.push(
            Diagnostic::error(
                code::ARGUMENT_NAME,
                format!("`{written}` has no parameter `{}` to match", name.name),
            )
            .with_span(name.span)
            .with_label("nothing here is written with a name to answer")
            .with_help(format!("leave the name off: `{}`", name.name)),
        );
    }
    said
}

/// A call through a value — a function pointer, a binding holding one — has no
/// parameters written with names for an argument to answer to.
pub(crate) fn no_names_written(args: &[Expr]) -> Vec<Diagnostic> {
    let mut said = Vec::new();
    for arg in args {
        let Expr::NamedArg { name, .. } = arg else {
            continue;
        };
        said.push(
            Diagnostic::error(
                code::ARGUMENT_NAME,
                "an argument name has no parameter to match here",
            )
            .with_span(name.span)
            .with_label("the value being called carries no parameter names")
            .with_help(format!(
                "leave the name off, or call the function by its own name: `{}(...)`",
                name.name
            )),
        );
    }
    said
}
