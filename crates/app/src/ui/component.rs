/// A component, and the functions that set what it has: what is taken with `into`, what is as it is, with its start, and
/// what it tells.
macro_rules! component {
    ($(#[$about:meta])* $name:ident { $($into:ident: $into_type:ty,)* ; $($plain:ident: $plain_type:ty = $start:expr,)* ; $($(#[$told:meta])* $on:ident: $value:ty,)* }) => {
        $(#[$about])*
        #[derive(gpui::IntoElement)]
        pub struct $name {
            pub(super) id: gpui::ElementId,
            $(pub(super) $into: $into_type,)*
            $(pub(super) $plain: $plain_type,)*
            $(pub(super) $on: $crate::ui::Handler<$value>,)*
        }

        impl $name {
            pub fn new(id: impl Into<gpui::ElementId>) -> Self {
                Self {
                    id: id.into(),
                    $($into: Default::default(),)*
                    $($plain: $start,)*
                    $($on: std::rc::Rc::new(|_, _, _| {}),)*
                }
            }

            $(#[allow(dead_code)]
            pub fn $into(mut self, $into: impl Into<$into_type>) -> Self {
                self.$into = $into.into();
                self
            })*

            $(#[allow(dead_code, clippy::wrong_self_convention)]
            pub fn $plain(mut self, $plain: $plain_type) -> Self {
                self.$plain = $plain;
                self
            })*

            $($(#[$told])*
            pub fn $on(mut self, handler: impl Fn($value, &mut gpui::Window, &mut gpui::App) + 'static) -> Self {
                self.$on = std::rc::Rc::new(handler);
                self
            })*
        }
    };
}

pub(super) use component;
