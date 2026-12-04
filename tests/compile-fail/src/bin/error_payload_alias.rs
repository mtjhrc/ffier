//! expected-error: mismatched types

mod aliases {
    #[allow(non_camel_case_types)]
    pub type bool = u8;
}

#[derive(Debug, ffier::FfiError)]
#[non_exhaustive]
pub enum Failure {
    #[ffier(code = 1)]
    Flag(aliases::bool),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("failure")
    }
}

impl std::error::Error for Failure {}

#[ffier::export]
pub fn fail() -> Result<(), Failure> {
    Err(Failure::Flag(2))
}

ffier::library_definition!(
    "ui",
    library_tag = 1,
    Failure = 1,
    trait ffier::builtins::Error = 2,
    trait ffier::builtins::PushStr = 3,
    ffier::builtins::Error for Failure,
    fn fail,
);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
