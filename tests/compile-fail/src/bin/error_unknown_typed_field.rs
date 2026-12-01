//! expected-error: FfiError: the #[ffier(unknown)] variant needs at least one field, all of them opaque

#[derive(Debug, ffier::FfiError)]
#[non_exhaustive]
pub enum Failure {
    #[ffier(code = 1, unknown)]
    Internal(Box<str>),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failure")
    }
}

fn main() {}
