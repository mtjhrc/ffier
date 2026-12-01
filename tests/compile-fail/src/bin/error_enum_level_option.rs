//! expected-error: FfiError takes no #[ffier] options on the enum

#[derive(Debug, ffier::FfiError)]
#[ffier(unknown)]
#[non_exhaustive]
pub enum Failure {
    #[ffier(code = 1, opaque)]
    Internal(Box<str>),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failure")
    }
}

fn main() {}
