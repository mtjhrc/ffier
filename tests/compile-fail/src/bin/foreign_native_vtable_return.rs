//! expected-error: the trait bound `Widget: ClientHandle
//! features: native

#[ffier::export]
pub trait WidgetSource {
    #[ffier(index = 0)]
    #[ffier(foreign_return = ::ffier_test_lib, c_name = "Widget")]
    fn widget(&self) -> ffier_test_lib::Widget;
}

ffier::library_definition!("ui", library_tag = 3, trait WidgetSource = 1);

fn main() {}
