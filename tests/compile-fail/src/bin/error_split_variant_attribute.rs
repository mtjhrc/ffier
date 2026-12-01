//! expected-error: FfiError: put all of a variant's options in one #[ffier(...)] attribute

#[derive(Debug, ffier::FfiError)]
#[non_exhaustive]
pub enum Failure {
    #[ffier(code = 1, opaque)]
    #[ffier(unknown)]
    Internal(Box<str>),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failure")
    }
}

fn main() {}
