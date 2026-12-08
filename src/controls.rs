use zgx::compose::prelude::*;

pub fn button() -> View {
    zgx::compose::button().cursor(Cursor::Pointer)
}

pub fn menu_item(label: impl Into<String>) -> View {
    zgx::compose::menu_item(label).cursor(Cursor::Pointer)
}
