//! Controls of AppKit among the elements of GPUI.

use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
};

use gpui::{
    AnyElement, App, Bounds, Div, Element, ElementId, Focusable, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, NativeView, ParentElement, Pixels, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_winui::{active_theme, paint::hsla, theme::keys};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObjectProtocol, Sel},
    sel,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSAutoresizingMaskOptions, NSColor, NSComboBoxDelegate, NSControl,
    NSControlTextEditingDelegate, NSEventType, NSScrollView, NSTableView, NSTextField, NSTextFieldDelegate, NSTextView,
    NSView,
};
use objc2_foundation::{NSNotification, NSObject, NSPoint, NSRect, NSSize, NSString};

/// Around a control, for its shadow and for the ring of the keyboard.
const ROOM: f64 = 4.0;
/// The code of the key.
const ESCAPE: u16 = 53;

thread_local! {
    /// What is behind the elements being laid out, from the outside in.
    static SURFACES: RefCell<Vec<Hsla>> = const { RefCell::new(Vec::new()) };
}

fn behind(cx: &App) -> Hsla {
    let window = || hsla(active_theme(cx).color(keys::SOLID_BACKGROUND_FILL_COLOR_BASE_BRUSH));
    SURFACES.with_borrow(|surfaces| surfaces.last().copied()).unwrap_or_else(window)
}

/// Something with a background. A native control is opaque, and must have the same one around it.
pub fn surface(color: Hsla, content: impl IntoElement) -> impl IntoElement {
    Surface { color, content: content.into_any_element() }
}

struct Surface {
    color: Hsla,
    content: AnyElement,
}

impl Surface {
    fn within<R>(&mut self, cx: &mut App, draw: impl FnOnce(&mut AnyElement, &mut App) -> R) -> R {
        let color = behind(cx).blend(self.color);
        SURFACES.with_borrow_mut(|surfaces| surfaces.push(color));
        let drawn = draw(&mut self.content, cx);
        SURFACES.with_borrow_mut(Vec::pop);
        drawn
    }
}

impl Element for Surface {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.within(cx, |content, cx| content.request_layout(window, cx)), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // A list makes its lines here.
        self.within(cx, |content, cx| content.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content.paint(window, cx);
    }
}

/// What the user does with a control.
pub enum Event {
    Acted,
    Typed,
    /// From the list of a field that has one, once it closes.
    Picked,
    /// From a field, which keeps the key for itself: back with Shift.
    Tabbed(bool),
}

type OnEvent = Box<dyn Fn(Event)>;

#[derive(Default)]
struct Heard {
    on_event: RefCell<Option<OnEvent>>,
    /// In the list that is open.
    has_picked: Cell<bool>,
}

define_class!(
    /// Hears what happens to a control.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Heard]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(act:))]
        fn act(&self, _: &AnyObject) {
            self.ivars().has_picked.set(false);
            self.tell(Event::Acted);
        }
    }

    unsafe impl NSControlTextEditingDelegate for Target {
        #[unsafe(method(controlTextDidChange:))]
        fn typed(&self, _: &NSNotification) {
            self.tell(Event::Typed);
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command(&self, control: &NSControl, editor: &NSTextView, command: Sel) -> Bool {
            let has_lines = control.downcast_ref::<NSTextField>().is_some_and(|field| !field.usesSingleLineMode());
            if has_lines && command == sel!(insertNewline:) {
                // SAFETY: the sender can be missing.
                let _: () = unsafe { msg_send![editor, insertNewlineIgnoringFieldEditor: None::<&AnyObject>] };
                return true.into();
            }
            let is_back = command == sel!(insertBacktab:);
            let is_tab = is_back || command == sel!(insertTab:);
            if is_tab {
                self.tell(Event::Tabbed(is_back));
            }
            is_tab.into()
        }
    }

    unsafe impl NSTextFieldDelegate for Target {}

    unsafe impl NSComboBoxDelegate for Target {
        #[unsafe(method(comboBoxWillPopUp:))]
        fn opens(&self, _: &NSNotification) {
            self.ivars().has_picked.set(false);
        }

        #[unsafe(method(comboBoxSelectionDidChange:))]
        fn picks(&self, _: &NSNotification) {
            self.ivars().has_picked.set(true);
        }

        #[unsafe(method(comboBoxWillDismiss:))]
        fn closes(&self, _: &NSNotification) {
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            let is_given_up = event.is_some_and(|e| e.r#type() == NSEventType::KeyDown && e.keyCode() == ESCAPE);
            if self.ivars().has_picked.take() && !is_given_up {
                self.tell(Event::Picked);
            }
        }
    }
);

impl Target {
    fn tell(&self, event: Event) {
        if let Some(on_event) = &*self.ivars().on_event.borrow() {
            on_event(event);
        }
    }
}

define_class!(
    /// Holds a control, and gives it the keyboard that GPUI gives to the view.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct Holder;

    impl Holder {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> Bool {
            true.into()
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> Bool {
            // Not now: a field that ends its editing gives the keyboard back here, and AppKit would never stop.
            // SAFETY: the method exists, and takes no argument.
            unsafe {
                let _: () = msg_send![
                    self,
                    performSelector: sel!(passOn),
                    withObject: None::<&AnyObject>,
                    afterDelay: 0.0f64
                ];
            }
            true.into()
        }

        #[unsafe(method(passOn))]
        fn pass_on(&self) {
            let (Some(window), Some(shown)) = (self.window(), self.subviews().firstObject()) else { return };
            let inside = shown.downcast_ref::<NSScrollView>().and_then(|scroll| scroll.documentView());
            let control = inside.unwrap_or(shown);
            let me: *const Self = self;
            // The user may have gone elsewhere.
            if window.firstResponder().is_some_and(|first| std::ptr::eq(Retained::as_ptr(&first).cast(), me)) {
                window.makeFirstResponder(Some(&control));
            }
        }
    }
);

/// A table moves inside this.
fn scrolled(table: &NSControl, main: MainThreadMarker) -> Retained<NSView> {
    let scroll = NSScrollView::new(main);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setDocumentView(Some(table));
    Retained::into_super(scroll)
}

/// A control, for as long as it is shown.
pub struct Native {
    pub control: Retained<NSControl>,
    holder: Retained<Holder>,
    view: NativeView,
    target: Retained<Target>,
    /// Events that the page does not know yet: until then what it says of the control is old.
    pending: Rc<Cell<usize>>,
    behind: Cell<Option<Hsla>>,
}

impl Native {
    /// `None` where there is no AppKit, as in the tests.
    pub fn of(
        id: ElementId,
        window: &mut Window,
        cx: &mut App,
        build: impl FnOnce(MainThreadMarker) -> Retained<NSControl>,
    ) -> Option<Rc<Self>> {
        let make = |window: &mut Window, cx: &mut App| {
            let main = MainThreadMarker::new()?;
            let control = build(main);
            let size = control.fittingSize();
            let frame =
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.width + 2.0 * ROOM, size.height + 2.0 * ROOM));
            // SAFETY: `initWithFrame:` is the designated initializer of `NSView`.
            let holder: Retained<Holder> = unsafe { msg_send![Holder::alloc(main), initWithFrame: frame] };
            holder.setWantsLayer(true);
            let shown = if control.downcast_ref::<NSTableView>().is_some() {
                scrolled(&control, main)
            } else {
                control.clone().into_super()
            };
            shown.setFrame(NSRect::new(NSPoint::new(ROOM, ROOM), size));
            shown.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            holder.addSubview(&shown);
            let target = Target::alloc(main).set_ivars(Heard::default());
            // SAFETY: `init` is the designated initializer of `NSObject`.
            let target: Retained<Target> = unsafe { msg_send![super(target), init] };
            // SAFETY: the target has the method, and lives as long as the control.
            unsafe {
                control.setTarget(Some(&target));
                control.setAction(Some(sel!(act:)));
            }
            if let Some(field) = control.downcast_ref::<NSTextField>() {
                // SAFETY: as above. The field does not keep it.
                unsafe { field.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*target))) };
            }
            // SAFETY: it is a live `NSView` without a superview, which GPUI retains.
            let view = unsafe { NativeView::new(NonNull::from(&*holder).cast(), window, cx) }.ok()?;
            Some(Rc::new(Self { control, holder, view, target, pending: Rc::default(), behind: Cell::new(None) }))
        };
        window.use_keyed_state(id, cx, |window, cx| make(window, cx)).read(cx).clone()
    }

    /// Whether the page knows all that the user did: only then it can change the control.
    pub fn is_settled(&self) -> bool {
        self.pending.get() == 0
    }

    /// `read` takes the value at once, if the event is of interest, `tell` gives it to the page as soon as GPUI can.
    pub fn on_event<T: 'static>(
        &self,
        read: impl Fn(&Event, &NSControl) -> Option<T> + 'static,
        tell: impl Fn(T, &mut Window, &mut App) + 'static,
        window: &Window,
        cx: &App,
    ) {
        let (handle, app, pending) = (window.window_handle(), cx.to_async(), self.pending.clone());
        let (control, tell) = (self.control.clone(), Rc::new(tell));
        // The target is owned by the control only through this, which the next render replaces.
        *self.target.ivars().on_event.borrow_mut() = Some(Box::new(move |event| {
            let (tell, settled) = (tell.clone(), pending.clone());
            let value = read(&event, &control);
            pending.set(pending.get() + 1);
            app.spawn(async move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    settled.set(settled.get() - 1);
                    match (value, event) {
                        (Some(value), _) => tell(value, window, cx),
                        (None, Event::Tabbed(false)) => window.focus_next(cx),
                        (None, Event::Tabbed(true)) => window.focus_prev(cx),
                        _ => {}
                    }
                    window.refresh();
                });
            })
            .detach();
        }));
    }

    pub fn label(&self, label: &SharedString) {
        if !label.is_empty() {
            self.control.setAccessibilityLabel(Some(&NSString::from_str(label)));
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.view.focus_handle(cx), cx);
    }

    /// As wide as its content, or as `width`.
    pub fn element(&self, width: Option<f32>, cx: &mut App) -> Div {
        // Now, and not at the start: some have nothing inside then.
        let size = self.control.fittingSize();
        let width = width.unwrap_or(size.width as f32);
        self.within(div().flex_none().w(px(width)).h(px(size.height as f32)), cx)
    }

    /// As large as what it is in.
    pub fn fill(&self, cx: &mut App) -> Div {
        self.within(div().size_full(), cx)
    }

    fn within(&self, space: Div, cx: &mut App) -> Div {
        let color = behind(cx);
        if self.behind.replace(Some(color)) != Some(color) {
            let rgb = gpui::Rgba::from(color);
            let [r, g, b] = [rgb.r, rgb.g, rgb.b].map(f64::from);
            if let Some(layer) = self.holder.layer() {
                layer.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0).CGColor()));
            }
            self.view.set_background(color, cx);
        }
        // Buttons and switches take it only if the user wants so in the settings of macOS.
        let takes_keys = self.control.acceptsFirstResponder() && self.control.isEnabled();
        let focus = self.view.focus_handle(cx).tab_stop(takes_keys);
        let room = px(ROOM as f32);
        space.relative().child(
            div()
                .absolute()
                .top(-room)
                .bottom(-room)
                .left(-room)
                .right(-room)
                .track_focus(&focus)
                .child(self.view.clone()),
        )
    }
}
