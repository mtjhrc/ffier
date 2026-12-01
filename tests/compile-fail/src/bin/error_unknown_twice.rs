//! expected-error: FfiError: `First` is already the #[ffier(unknown)] variant

#[derive(Debug, ffier::FfiError)]
#[non_exhaustive]
pub enum Failure {
    #[ffier(code = 1, opaque, unknown)]
    First(Box<str>),
    #[ffier(code = 2, opaque, unknown)]
    Second(Box<str>),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failure")
    }
}

fn main() {}
