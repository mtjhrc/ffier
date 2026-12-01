//! expected-error: mismatched types

macro_rules! error_enum {
    ($name:ident) => {
        #[derive(Debug, ffier::FfiError)]
        #[non_exhaustive]
        pub enum $name {
            #[ffier(code = 1)]
            Failed(),
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("failure")
            }
        }

        impl std::error::Error for $name {}
    };
}

error_enum!(GoodError);
error_enum!(OtherError);

mod aliases {
    pub type GoodError = super::OtherError;
}

#[ffier::export]
pub fn fail() -> Result<(), aliases::GoodError> {
    Err(OtherError::Failed())
}

ffier::library_definition!(
    "ui",
    library_tag = 1,
    GoodError = 1,
    OtherError = 2,
    trait ffier::builtins::Error = 3,
    trait ffier::builtins::PushStr = 4,
    ffier::builtins::Error for GoodError,
    ffier::builtins::Error for OtherError,
    fn fail,
);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
