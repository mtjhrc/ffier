//! expected-error: FfiError: code 1 is already used by `First`

#[derive(Debug, ffier::FfiError)]
#[non_exhaustive]
pub enum Failure {
    #[ffier(code = 1)]
    First(),
    #[ffier(code = 1)]
    Second(u8),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failure")
    }
}

fn main() {}
