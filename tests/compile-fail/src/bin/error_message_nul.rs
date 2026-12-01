//! expected-error: FfiError: a message cannot contain a NUL character

#[derive(Debug, ffier::FfiError)]
#[non_exhaustive]
pub enum Failure {
    #[ffier(code = 1, message = "before\0after")]
    First(),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failure")
    }
}

fn main() {}
