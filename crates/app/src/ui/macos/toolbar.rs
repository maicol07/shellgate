//! The panes of the settings in the bar of their window, as in the programs of Apple.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{App, SharedString, Window};
use gpui_winui::icons::Glyph;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSImage, NSToolbar, NSToolbarDelegate, NSToolbarItem, NSToolbarItemIdentifier, NSView, NSWindowToolbarStyle,
};
use objc2_foundation::{NSArray, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::symbols::symbol_name;

type OnChoose = Box<dyn Fn(usize)>;

#[derive(Default)]
struct Shown {
    items: RefCell<Vec<Retained<NSToolbarItem>>>,
    on_choose: RefCell<Option<OnChoose>>,
}

define_class!(
    /// Gives the panes to the bar, and hears which one the user chooses.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Shown]
    struct Panes;

    unsafe impl NSObjectProtocol for Panes {}

    impl Panes {
        #[unsafe(method(choose:))]
        fn choose(&self, item: &NSToolbarItem) {
            if let (Some(on_choose), Ok(pane)) = (&*self.ivars().on_choose.borrow(), usize::try_from(item.tag())) {
                on_choose(pane);
            }
        }
    }

    unsafe impl NSToolbarDelegate for Panes {
        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn item(&self, _: &NSToolbar, id: &NSToolbarItemIdentifier, _: bool) -> Option<Retained<NSToolbarItem>> {
            self.ivars().items.borrow().iter().find(|item| &*item.itemIdentifier() == id).cloned()
        }

        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn shown(&self, _: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            self.identifiers()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            self.identifiers()
        }

        #[unsafe(method_id(toolbarSelectableItemIdentifiers:))]
        fn selectable(&self, _: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            self.identifiers()
        }
    }
);

impl Panes {
    fn identifiers(&self) -> Retained<NSArray<NSToolbarItemIdentifier>> {
        let ids: Vec<_> = self.ivars().items.borrow().iter().map(|item| item.itemIdentifier()).collect();
        NSArray::from_retained_slice(&ids)
    }
}

struct Bar {
    bar: Retained<NSToolbar>,
    /// The bar does not keep it.
    panes: Retained<Panes>,
    /// What the page said last: until it says another one, the bar is right.
    chosen: Cell<Option<usize>>,
}

/// `None` where there is no AppKit, as in the tests.
fn bar(panes: &[(SharedString, Glyph)], window: &Window) -> Option<Rc<Bar>> {
    let main = MainThreadMarker::new()?;
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
    // SAFETY: GPUI gives the view of a window that is open, on the main thread.
    let shown = unsafe { handle.ns_view.cast::<NSView>().as_ref() }.window()?;
    let delegate = Panes::alloc(main).set_ivars(Shown::default());
    // SAFETY: `init` is the designated initializer of `NSObject`.
    let delegate: Retained<Panes> = unsafe { msg_send![super(delegate), init] };
    let items = panes.iter().enumerate().map(|(index, (_, glyph))| {
        let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(main), &identifier(index));
        item.setTag(index.cast_signed());
        let image = symbol_name(*glyph).and_then(|name| {
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
        });
        item.setImage(image.as_deref());
        // SAFETY: the target has the method, and lives as long as the window.
        unsafe {
            item.setTarget(Some(&delegate));
            item.setAction(Some(sel!(choose:)));
        }
        item
    });
    *delegate.ivars().items.borrow_mut() = items.collect();
    let bar = NSToolbar::initWithIdentifier(NSToolbar::alloc(main), &NSString::from_str("settings"));
    bar.setAllowsUserCustomization(false);
    bar.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    shown.setToolbarStyle(NSWindowToolbarStyle::Preference);
    shown.setToolbar(Some(&bar));
    Some(Rc::new(Bar { bar, panes: delegate, chosen: Cell::new(None) }))
}

fn identifier(index: usize) -> Retained<NSString> {
    NSString::from_str(&index.to_string())
}

/// Shows the panes of a window in its bar, and the chosen one in its title. To be called at every render.
pub fn window_panes(
    panes: &[(SharedString, Glyph)],
    chosen: usize,
    on_choose: impl Fn(usize, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    window.set_window_title(&panes[chosen].0);
    let Some(shown) = window.use_keyed_state("panes", cx, |window, _| bar(panes, window)).read(cx).clone() else {
        return;
    };
    // The language may have changed.
    for (item, (label, _)) in shown.panes.ivars().items.borrow().iter().zip(panes) {
        let label = NSString::from_str(label);
        if item.label() != label {
            item.setLabel(&label);
        }
    }
    if shown.chosen.replace(Some(chosen)) != Some(chosen) {
        shown.bar.setSelectedItemIdentifier(Some(&identifier(chosen)));
    }
    let (app, on_choose) = (cx.to_async(), Rc::new(on_choose));
    *shown.panes.ivars().on_choose.borrow_mut() = Some(Box::new(move |pane| {
        let on_choose = on_choose.clone();
        app.spawn(async move |cx| cx.update(|cx| on_choose(pane, cx))).detach();
    }));
}
