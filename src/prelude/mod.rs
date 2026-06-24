//! Bundled intrinsic "headers".
//!
//! DefinedCXX does not parse real system headers. Instead it ships a tiny set
//! of header source files that declare the built-in surface the compiler
//! recognizes (for example `std::cout` from `<iostream>`). They are embedded at
//! compile time with the std [`include_str!`] macro — no build script and no
//! filesystem access at run time.

/// The bundled `<iostream>` intrinsic prelude text.
const IOSTREAM: &str = include_str!("iostream.dcxx");

/// Returns the bundled header text for `name` (the spelling inside `<...>` or
/// `"..."`), or `None` if no such header is bundled.
#[must_use]
pub fn lookup(name: &str) -> Option<&'static str> {
    match name {
        "iostream" => Some(IOSTREAM),
        _ => None,
    }
}
