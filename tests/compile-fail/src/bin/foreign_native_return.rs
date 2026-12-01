//! expected-error: the trait bound `Widget: ClientHandle
//! features: native

#[ffier::export]
#[ffier(foreign_return = ::ffier_test_lib, c_name = "Widget")]
pub fn make_widget() -> ffier_test_lib::Widget {
    ffier_test_lib::Widget::new()
}

ffier::library_definition!("ui", library_tag = 3, fn make_widget);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
