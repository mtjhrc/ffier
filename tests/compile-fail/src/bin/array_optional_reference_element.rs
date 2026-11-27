//! expected-error: a fixed-size array of references is not supported

#[ffier::export]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Value {
    pub word: usize,
}

#[ffier::export]
pub fn first_word(values: [Option<&Value>; 1]) -> usize {
    values[0].map_or(0, |value| value.word)
}

ffier::library_definition!("ui", library_tag = 1, value Value, fn first_word);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
