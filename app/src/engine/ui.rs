//! Shared controls on gpui-component (docs/09-ui-adoption-plan.md, Phase D).
//!
//! A control that more than one surface draws lives here once, built on a prebuilt component,
//! instead of as a private copy in each surface. Its colours come from Spool's palette through
//! [`crate::theme::sync_components`].

use std::rc::Rc;

use gpui::{px, InteractiveElement, SharedString, Styled};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::{Disableable as _, Sizable};

/// How loudly a button asks to be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// A secondary action.
    Quiet,
    /// The surface's main action.
    Primary,
}

/// A 22 px push button. `id` is also its debug selector, the name the window tests click it by.
///
/// Dim it with gpui-component's `.disabled(true)`, and attach `on_click` only when it is
/// enabled: gpui-component keeps a disabled button's click handler wired.
pub fn button(id: impl Into<SharedString>, label: impl Into<SharedString>, tone: Tone) -> Button {
    let id = id.into();
    let selector = id.clone();
    let button = Button::new(id)
        .label(label)
        .small()
        .h(px(22.0))
        .text_xs()
        .debug_selector(move || selector.to_string());
    match tone {
        Tone::Quiet => button.secondary(),
        Tone::Primary => button.primary(),
    }
}

/// A [`button`] wired to `on_click`, or dimmed and inert when there is nothing to run.
pub fn action<T: 'static>(
    id: impl Into<SharedString>,
    label: &str,
    tone: Tone,
    on_click: Option<impl Fn(&mut T, &mut gpui::Window, &mut gpui::Context<T>) + 'static>,
    cx: &mut gpui::Context<T>,
) -> Button {
    let button = button(id, label.to_owned(), tone).disabled(on_click.is_none());
    match on_click {
        Some(on_click) => {
            button.on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)))
        }
        None => button,
    }
}

/// A borderless 20 px button that shows one glyph or a short word (＋, ⊘, ‹, ×, Clear): the
/// small actions in a panel's headers and rows. `id` is also its debug selector.
pub fn glyph(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Button {
    let id = id.into();
    let selector = id.clone();
    Button::new(id)
        .label(label)
        .ghost()
        .xsmall()
        .h(px(20.0))
        .text_xs()
        .debug_selector(move || selector.to_string())
}

/// A borderless square button that shows `icon` (one of Spool's own icons), `size` points
/// across. `id` is also its debug selector.
pub fn icon_button(id: impl Into<SharedString>, size: f32, icon: impl gpui::IntoElement) -> Button {
    use gpui::ParentElement;
    let id = id.into();
    let selector = id.clone();
    Button::new(id)
        .ghost()
        .size(px(size))
        .child(icon)
        .debug_selector(move || selector.to_string())
}

/// A 12 px checkbox with its label. `state` is `None` when a selection disagrees: the box
/// draws as mixed, and a click turns it on. `id` is also its debug selector.
///
/// The caller attaches `on_click`, which receives the state the click asks for.
pub fn checkbox(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    state: Option<bool>,
) -> Checkbox {
    unlabelled_checkbox(id, state).label(label.into())
}

/// [`checkbox`] without a label, for a caller that draws its own beside the box as a child.
pub fn unlabelled_checkbox(id: impl Into<SharedString>, state: Option<bool>) -> Checkbox {
    let id = id.into();
    let selector = id.clone();
    Checkbox::new(id)
        .xsmall()
        .checked(state == Some(true))
        .indeterminate(state.is_none())
        .debug_selector(move || selector.to_string())
}

/// A row of a list or sidebar on gpui-component's ListItem: highlighted on hover, and filled
/// when `selected`. `id` is also its debug selector. The caller adds its content and click.
pub fn row(id: impl Into<SharedString>, selected: bool) -> gpui_component::list::ListItem {
    let id = id.into();
    let selector = id.clone();
    gpui_component::list::ListItem::new(id)
        .selected(selected)
        .rounded_md()
        .text_size(px(12.0))
        .debug_selector(move || selector.to_string())
}

/// One row of a [`dropdown`]: its debug selector, label, check mark and what it does, or a
/// heading or separator between rows.
pub struct MenuOption<T> {
    id: SharedString,
    label: SharedString,
    checked: bool,
    enabled: bool,
    kind: RowKind,
    run: OnPick<T>,
    free: Option<FreePick>,
    hint: Option<SharedString>,
    mark: Option<Rc<dyn Fn() -> gpui::AnyElement>>,
}

/// What a picked [`MenuOption`] runs: the host, with the window for a row that moves focus.
type OnPick<T> = Rc<dyn Fn(&mut T, &mut gpui::Window, &mut gpui::Context<T>)>;

/// What a picked [`free_option`] runs: no host, only the window and the app.
type FreePick = Rc<dyn Fn(&mut gpui::Window, &mut gpui::App)>;

/// What a [`MenuOption`] is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Choice,
    Heading,
    Separator,
}

/// A row of a [`dropdown`] that runs `run` on the host when picked.
pub fn option<T>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    run: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
) -> MenuOption<T> {
    option_in_window(id, label, move |host, _window, cx| run(host, cx))
}

/// [`option`] for a row whose action needs the window, such as one that moves the focus.
pub fn option_in_window<T>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    run: impl Fn(&mut T, &mut gpui::Window, &mut gpui::Context<T>) + 'static,
) -> MenuOption<T> {
    MenuOption {
        id: id.into(),
        label: label.into(),
        checked: false,
        enabled: true,
        kind: RowKind::Choice,
        run: Rc::new(run),
        free: None,
        hint: None,
        mark: None,
    }
}

/// A row for a surface with no host view (a callback-driven bar, a panel that holds only
/// shared state): picking it runs `run` with the window and the app.
pub fn free_option(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    run: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> MenuOption<()> {
    MenuOption {
        free: Some(Rc::new(run)),
        ..option(id, label, |_, _| {})
    }
}

/// A heading over the rows after it.
pub fn heading<T>(label: impl Into<SharedString>) -> MenuOption<T> {
    MenuOption {
        kind: RowKind::Heading,
        ..option("", label, |_, _| {})
    }
}

/// A line between rows.
pub fn separator<T>() -> MenuOption<T> {
    MenuOption {
        kind: RowKind::Separator,
        ..option("", "", |_, _| {})
    }
}

impl<T> MenuOption<T> {
    /// Show the row's check mark.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Show `hint` (a shortcut, a count) at the row's right edge.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Draw `mark` (an icon) before the label.
    pub fn mark(mut self, mark: impl Fn() -> gpui::AnyElement + 'static) -> Self {
        self.mark = Some(Rc::new(mark));
        self
    }

    /// Draw the row muted and let it run nothing.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// A drop-down on gpui-component's Button and PopupMenu: the button shows `label` and opens
/// `options` under it; picking one closes the menu and runs it on the host. The menu owns its
/// open state. `id` is the button's debug selector and each option's id is its row's.
pub fn dropdown<T: 'static>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    options: Vec<MenuOption<T>>,
    cx: &mut gpui::Context<T>,
) -> impl gpui::IntoElement {
    let id = id.into();
    let trigger = button(id.clone(), label, Tone::Quiet)
        .dropdown_caret(true)
        .w_full()
        .justify_between();
    let host = Some(cx.entity().downgrade());
    measured(
        id.clone(),
        popup(
            trigger,
            options,
            None,
            Some(id),
            host,
            gpui::Anchor::TopLeft,
        ),
    )
}

/// [`dropdown`] for a surface with no host view: its rows are [`free_option`]s.
pub fn free_dropdown(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    options: Vec<MenuOption<()>>,
) -> impl gpui::IntoElement {
    let id = id.into();
    let trigger = button(id.clone(), label, Tone::Quiet)
        .dropdown_caret(true)
        .w_full()
        .justify_between();
    measured(
        id.clone(),
        popup(
            trigger,
            options,
            None,
            Some(id),
            None,
            gpui::Anchor::TopLeft,
        ),
    )
}

/// [`menu`] for a surface with no host view: its rows are [`free_option`]s.
pub fn free_menu(trigger: Button, options: Vec<MenuOption<()>>) -> impl gpui::IntoElement {
    popup(trigger, options, None, None, None, gpui::Anchor::TopLeft)
}

/// A [`dropdown`] that also runs `on_open` on the host each time its menu opens.
pub fn dropdown_with_open<T: 'static>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    options: Vec<MenuOption<T>>,
    on_open: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    cx: &mut gpui::Context<T>,
) -> impl gpui::IntoElement {
    let id = id.into();
    let trigger = button(id.clone(), label, Tone::Quiet)
        .dropdown_caret(true)
        .w_full()
        .justify_between();
    measured(
        id.clone(),
        popup(
            trigger,
            options,
            Some(Rc::new(on_open)),
            Some(id),
            Some(cx.entity().downgrade()),
            gpui::Anchor::TopLeft,
        ),
    )
}

/// `trigger` opening `options` in gpui-component's PopupMenu, as [`dropdown`] does.
pub fn menu<T: 'static>(
    trigger: Button,
    options: Vec<MenuOption<T>>,
    cx: &mut gpui::Context<T>,
) -> impl gpui::IntoElement {
    popup(
        trigger,
        options,
        None,
        None,
        Some(cx.entity().downgrade()),
        gpui::Anchor::TopLeft,
    )
}

/// [`menu`] opening upward from the trigger's top edge, for a bar at the window's bottom.
pub fn menu_above<T: 'static>(
    trigger: Button,
    options: Vec<MenuOption<T>>,
    cx: &mut gpui::Context<T>,
) -> impl gpui::IntoElement {
    let host = Some(cx.entity().downgrade());
    popup(trigger, options, None, None, host, gpui::Anchor::BottomLeft)
}

/// [`menu`] that also runs `on_open` on the host as the menu opens.
pub fn menu_with_open<T: 'static>(
    trigger: Button,
    options: Vec<MenuOption<T>>,
    on_open: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    cx: &mut gpui::Context<T>,
) -> impl gpui::IntoElement {
    popup(
        trigger,
        options,
        Some(Rc::new(on_open)),
        None,
        Some(cx.entity().downgrade()),
        gpui::Anchor::TopLeft,
    )
}

thread_local! {
    /// Each full-width drop-down's last painted width, by trigger id.
    static WIDTHS: std::cell::RefCell<std::collections::HashMap<SharedString, gpui::Pixels>> =
        Default::default();
}

/// A full-width drop-down whose menu is never narrower than the button.
///
/// The menu is built during the frame that opens it, before that frame paints,
/// so the width comes from the frame before, kept by trigger id.
// ponytail: one entry per drop-down id ever drawn; ids are a fixed set.
fn measured(id: SharedString, trigger: gpui::AnyElement) -> gpui::Div {
    use gpui::{canvas, div, ParentElement};
    div().relative().w_full().child(trigger).child(
        canvas(
            move |bounds, _, _| {
                WIDTHS.with(|widths| widths.borrow_mut().insert(id, bounds.size.width));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

/// Code a menu runs on its host: an option when picked, a drop-down when it opens.
type OnOpen<T> = Rc<dyn Fn(&mut T, &mut gpui::Context<T>)>;

/// The menu every drop-down builds. `host` is `None` for [`free_option`] rows.
fn popup<T: 'static>(
    trigger: Button,
    options: Vec<MenuOption<T>>,
    on_open: Option<OnOpen<T>>,
    width_of: Option<SharedString>,
    host: Option<gpui::WeakEntity<T>>,
    anchor: gpui::Anchor,
) -> gpui::AnyElement {
    use gpui::IntoElement;
    use gpui_component::menu::DropdownMenu;
    let opener = host.clone();
    let options = Rc::new(options);
    trigger
        .dropdown_menu_with_anchor(anchor, move |mut menu, _window, _cx| {
            let width = width_of
                .as_ref()
                .and_then(|id| WIDTHS.with(|widths| widths.borrow().get(id).copied()));
            if let Some(width) = width {
                menu = menu.min_w(width);
            }
            fill(menu, &options, &host)
        })
        .on_open_change(move |open, _window, cx| {
            if let (true, Some(on_open), Some(opener)) = (*open, on_open.as_ref(), &opener) {
                let _ = opener.update(cx, |host, cx| {
                    on_open(host, cx);
                    cx.notify();
                });
            }
        })
        .into_any_element()
}

/// `options` as the rows of gpui-component's `menu`, each running on `host`.
fn fill<T: 'static>(
    mut menu: gpui_component::menu::PopupMenu,
    options: &[MenuOption<T>],
    host: &Option<gpui::WeakEntity<T>>,
) -> gpui_component::menu::PopupMenu {
    use gpui::{div, ParentElement};
    use gpui_component::menu::PopupMenuItem;
    for option in options {
        match option.kind {
            RowKind::Heading => {
                menu = menu.label(option.label.clone());
                continue;
            }
            RowKind::Separator => {
                menu = menu.separator();
                continue;
            }
            RowKind::Choice => {}
        }
        let selector = option.id.clone();
        let label = option.label.clone();
        let hint = option.hint.clone();
        let mark = option.mark.clone();
        let run = Rc::clone(&option.run);
        let free = option.free.clone();
        let host = host.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, _| {
                let selector = selector.clone();
                div()
                    .debug_selector(move || selector.to_string())
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .children(mark.as_ref().map(|mark| mark()))
                    .child(div().flex_1().child(label.clone()))
                    .children(hint.clone().map(|hint| {
                        div()
                            .text_color(gpui::rgb(crate::theme::tokens_now().text_tertiary))
                            .child(hint)
                    }))
            })
            .checked(option.checked)
            .disabled(!option.enabled)
            .on_click(move |_, window, cx| {
                if let Some(free) = &free {
                    free(window, cx);
                    window.refresh();
                } else if let Some(host) = &host {
                    let run = Rc::clone(&run);
                    let _ = host.update(cx, |host, cx| {
                        run(host, window, cx);
                        cx.notify();
                    });
                }
            }),
        );
    }
    menu
}

/// `element` opening `options` in gpui-component's PopupMenu on a right-click
/// (or Shift+F10), at the pointer.
pub fn context_menu<T: 'static, E>(
    element: E,
    options: Vec<MenuOption<T>>,
    cx: &mut gpui::Context<T>,
) -> gpui_component::menu::ContextMenu<E>
where
    E: gpui_component::menu::ContextMenuExt + gpui::ParentElement + Styled + 'static,
{
    let host = Some(cx.entity().downgrade());
    let options = Rc::new(options);
    element.context_menu(move |menu, _window, _cx| fill(menu, &options, &host))
}

/// Install the prebuilt components' globals once per app: their theme, root and key contexts.
/// The app runs it from `lifecycle::install`; test windows run it through [`test_window`].
pub fn init(cx: &mut gpui::App) {
    if !cx.has_global::<gpui_component::theme::Theme>() {
        gpui_component::init(cx);
    }
    if !cx.has_global::<ely_core::theme::Theme>() {
        init_ely(cx);
    }
}

/// Ely's theme, fonts and key context. A failure (an asset source without Ely's files) still
/// installs Ely's theme, so an Ely widget draws with Spool's fonts instead of panicking.
#[cfg(not(test))]
fn init_ely(cx: &mut gpui::App) {
    if let Err(error) = ely_core::init(cx) {
        eprintln!("ely: {error:#}");
        ely_core::theme::Theme::init(cx);
    }
}

/// Tests have no asset source or platform fonts: Ely's theme alone.
#[cfg(test)]
fn init_ely(cx: &mut gpui::App) {
    ely_core::theme::Theme::init(cx);
}

/// `TestAppContext::add_window_view` for a view that may draw prebuilt components: the
/// components' globals are installed first, as the app installs them before its window opens.
#[cfg(test)]
pub fn test_window<V: gpui::Render + 'static>(
    cx: &mut gpui::TestAppContext,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::Context<V>) -> V,
) -> (gpui::Entity<V>, &mut gpui::VisualTestContext) {
    cx.update(init);
    cx.add_window_view(build)
}

type OnChange<T> = std::rc::Rc<dyn Fn(&mut T, &str, &mut gpui::Context<T>)>;
type OnEnter<T> = std::rc::Rc<dyn Fn(&mut T, &mut gpui::Context<T>)>;
/// Up or Down in a number field, as steps: one, or ten with Shift.
type OnStep<T> = std::rc::Rc<dyn Fn(&mut T, f32, &mut gpui::Context<T>)>;

/// A one-line text field on gpui-component's Input. The host's model keeps the text: each
/// change is handed to `on_change`, and a model the host changed itself is put back in the
/// field on the next frame. Escape clears it, unless the field has an `on_escape`. `id` is also
/// its debug selector.
#[derive(gpui::IntoElement)]
pub struct TextField<T: 'static> {
    id: SharedString,
    text: SharedString,
    placeholder: SharedString,
    host: gpui::WeakEntity<T>,
    on_change: OnChange<T>,
    on_enter: Option<OnEnter<T>>,
    on_escape: Option<OnEnter<T>>,
    on_step: Option<OnStep<T>>,
    autofocus: bool,
}

/// A [`TextField`] showing `text`, which `on_change` writes back to the host's model.
pub fn text_field<T: 'static>(
    id: impl Into<SharedString>,
    text: &str,
    placeholder: impl Into<SharedString>,
    on_change: impl Fn(&mut T, &str, &mut gpui::Context<T>) + 'static,
    cx: &mut gpui::Context<T>,
) -> TextField<T> {
    TextField {
        id: id.into(),
        text: SharedString::from(text.to_owned()),
        placeholder: placeholder.into(),
        host: cx.weak_entity(),
        on_change: std::rc::Rc::new(on_change),
        on_enter: None,
        on_escape: None,
        on_step: None,
        autofocus: false,
    }
}

impl<T: 'static> TextField<T> {
    /// What Enter in the field does.
    pub fn on_enter(mut self, on_enter: impl Fn(&mut T, &mut gpui::Context<T>) + 'static) -> Self {
        self.on_enter = Some(std::rc::Rc::new(on_enter));
        self
    }

    /// What Escape in the field does, in place of clearing it.
    pub fn on_escape(
        mut self,
        on_escape: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
    ) -> Self {
        self.on_escape = Some(std::rc::Rc::new(on_escape));
        self
    }

    /// A number field: Up and Down step the value instead of moving the caret, by one or, with
    /// Shift, by ten. It draws no frame of its own, for a row that already has one.
    ///
    /// Not gpui-component's NumberInput: that one steps by itself and leaves Shift+Up to the
    /// text selection.
    pub fn on_step(
        mut self,
        on_step: impl Fn(&mut T, f32, &mut gpui::Context<T>) + 'static,
    ) -> Self {
        self.on_step = Some(std::rc::Rc::new(on_step));
        self
    }

    /// Take the keyboard when the field first appears, as a window that asks for one value does.
    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }
}

/// A [`text_field`] over a panel's open draft. Typing writes the buffer `text_of` finds in the
/// panel's state, Enter runs the action `commit` makes of it on the host, and Escape is `cancel`.
/// It opens focused with its text selected.
#[allow(clippy::too_many_arguments)]
pub fn draft_field<T: 'static, S: 'static, A>(
    id: impl Into<SharedString>,
    text: &str,
    placeholder: &str,
    state: &std::rc::Rc<std::cell::RefCell<S>>,
    text_of: fn(&mut S) -> Option<&mut String>,
    cancel: fn(&mut S) -> bool,
    commit: impl Fn(&mut S) -> Option<A> + 'static,
    run: impl Fn(&mut T, A, &mut gpui::Context<T>) + 'static,
    cx: &mut gpui::Context<T>,
) -> TextField<T> {
    let (typed, entered, escaped) = (state.clone(), state.clone(), state.clone());
    text_field(
        id,
        text,
        placeholder,
        move |_: &mut T, text, cx| {
            if let Some(buffer) = text_of(&mut typed.borrow_mut()) {
                text.clone_into(buffer);
            }
            cx.notify();
        },
        cx,
    )
    .on_enter(move |host: &mut T, cx| {
        let action = commit(&mut entered.borrow_mut());
        if let Some(action) = action {
            run(host, action, cx);
        }
        cx.notify();
    })
    .on_escape(move |_: &mut T, cx| {
        cancel(&mut escaped.borrow_mut());
        cx.notify();
    })
    .autofocus()
}

thread_local! {
    /// Every live field's focus, held weakly: a field that stops being drawn drops out.
    static FIELDS: std::cell::RefCell<Vec<gpui::WeakFocusHandle>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Count a field that is not a [`TextField`] (a textarea) in [`text_field_has_focus`].
pub fn register_field(focus: &gpui::FocusHandle) {
    FIELDS.with(|fields| fields.borrow_mut().push(focus.downgrade()));
}

/// Whether a [`TextField`] has the keyboard. The shell's key table asks first: a typed
/// key belongs to the field, never to a tool shortcut or a hand-routed draft.
pub fn text_field_has_focus(window: &gpui::Window) -> bool {
    FIELDS.with(|fields| {
        let mut fields = fields.borrow_mut();
        fields.retain(|handle| handle.upgrade().is_some());
        fields
            .iter()
            .filter_map(gpui::WeakFocusHandle::upgrade)
            .any(|handle| handle.is_focused(window))
    })
}

/// The field's state across frames: gpui-component's input and the host's handlers, which
/// each frame refreshes because they close over that frame's state.
struct FieldState<T: 'static> {
    input: gpui::Entity<gpui_component::input::InputState>,
    host: gpui::WeakEntity<T>,
    on_change: Option<OnChange<T>>,
    on_enter: Option<OnEnter<T>>,
    _events: gpui::Subscription,
}

impl<T: 'static> gpui::RenderOnce for TextField<T> {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl gpui::IntoElement {
        use gpui::prelude::FluentBuilder;
        use gpui::{AppContext, ParentElement};
        use gpui_base::actions::{SelectDown, SelectUp};
        use gpui_component::input::{Input, InputEvent, InputState, MoveDown, MoveUp};

        let key = SharedString::from(format!("{}-state", self.id));
        let (text, placeholder, autofocus) =
            (self.text.clone(), self.placeholder.clone(), self.autofocus);
        let clears = self.on_escape.is_none();
        let field = window.use_keyed_state(key, cx, move |window, cx| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            });
            input.update(cx, |state, _| state.set_clean_on_escape(clears));
            let focus = gpui::Focusable::focus_handle(input.read(cx), cx).downgrade();
            FIELDS.with(|fields| fields.borrow_mut().push(focus));
            if autofocus {
                let input = input.clone();
                // Focused with its text selected, so typing replaces it.
                window.defer(cx, move |window, cx| {
                    // Asked of the input itself: an action goes to whatever had the focus in the
                    // last frame, which this field was not in.
                    input.update(cx, |state, cx| {
                        state.focus(window, cx);
                        state.select_all(window, cx);
                    });
                });
            }
            let events = cx.subscribe_in(
                &input,
                window,
                |field: &mut FieldState<T>, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        if let Some(on_change) = field.on_change.clone() {
                            let text = input.read(cx).value();
                            let _ = field.host.update(cx, |host, cx| on_change(host, &text, cx));
                        }
                    }
                    InputEvent::PressEnter { .. } => {
                        if let Some(on_enter) = field.on_enter.clone() {
                            let _ = field.host.update(cx, |host, cx| on_enter(host, cx));
                        }
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
            FieldState {
                input,
                host: gpui::WeakEntity::new_invalid(),
                on_change: None,
                on_enter: None,
                _events: events,
            }
        });
        let input = field.update(cx, |field, _| {
            field.host = self.host;
            field.on_change = Some(self.on_change);
            field.on_enter = self.on_enter;
            field.input.clone()
        });
        // The model changed under the field (a reset, a clear): show the model's text.
        if input.read(cx).value() != self.text {
            input.update(cx, |state, cx| state.set_value(self.text, window, cx));
        }
        let selector = self.id.clone();
        let escape = self.on_escape.map(|on_escape| {
            let host = field.read(cx).host.clone();
            // The input passes Escape on when it does not clear: it arrives here.
            move |_: &gpui_component::input::Escape, _: &mut gpui::Window, cx: &mut gpui::App| {
                let _ = host.update(cx, |host, cx| on_escape(host, cx));
            }
        });
        gpui::div()
            .id(self.id)
            .debug_selector(move || selector.to_string())
            .w_full()
            .when_some(escape, |this, escape| this.on_action(escape))
            .map(|this| {
                let Some(on_step) = self.on_step else {
                    return this.child(Input::new(&input).xsmall());
                };
                let host = field.read(cx).host.clone();
                let step = move |by: f32| {
                    let (host, on_step) = (host.clone(), on_step.clone());
                    move |cx: &mut gpui::App| {
                        let _ = host.update(cx, |host, cx| on_step(host, by, cx));
                        cx.stop_propagation();
                    }
                };
                let (up, down) = (step(1.0), step(-1.0));
                let (ten_up, ten_down) = (step(10.0), step(-10.0));
                this.capture_action(move |_: &MoveUp, _, cx| up(cx))
                    .capture_action(move |_: &MoveDown, _, cx| down(cx))
                    .capture_action(move |_: &SelectUp, _, cx| ten_up(cx))
                    .capture_action(move |_: &SelectDown, _, cx| ten_down(cx))
                    .child(Input::new(&input).xsmall().appearance(false))
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui::{div, Context, IntoElement, ParentElement, Render, Styled, TestAppContext, Window};

    struct Host {
        text: String,
        escaped: bool,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().w(gpui::px(300.0)).child(
                super::text_field(
                    "field",
                    &self.text.clone(),
                    "hint",
                    |host: &mut Host, text, cx| {
                        host.text = text.to_owned();
                        cx.notify();
                    },
                    cx,
                )
                .on_escape(|host: &mut Host, cx| {
                    host.escaped = true;
                    cx.notify();
                }),
            )
        }
    }

    #[gpui::test]
    fn the_field_follows_its_model_and_hands_escape_on(cx: &mut TestAppContext) {
        let (host, window) = super::test_window(cx, |_, _| Host {
            text: String::new(),
            escaped: false,
        });
        window.run_until_parked();
        let field = window.debug_bounds("field").expect("the field is drawn");
        window.simulate_click(field.center(), gpui::Modifiers::none());
        window.simulate_input("ab");
        window.run_until_parked();
        assert_eq!(host.read_with(window, |h, _| h.text.clone()), "ab");

        // The host clears its model: the field shows the model, so typing starts over.
        host.update(window, |h, cx| {
            h.text.clear();
            cx.notify();
        });
        window.run_until_parked();
        window.simulate_input("c");
        window.run_until_parked();
        assert_eq!(host.read_with(window, |h, _| h.text.clone()), "c");

        // With an on_escape, Escape is the host's and the text stays.
        window.simulate_keystrokes("escape");
        window.run_until_parked();
        assert!(host.read_with(window, |h, _| h.escaped));
        assert_eq!(host.read_with(window, |h, _| h.text.clone()), "c");
    }

    /// The shell asks this before its key table: a focused field owns typed keys.
    #[gpui::test]
    fn a_clicked_field_reports_that_it_has_the_keyboard(cx: &mut TestAppContext) {
        let (_host, window) = super::test_window(cx, |_, _| Host {
            text: String::new(),
            escaped: false,
        });
        window.run_until_parked();
        assert!(!window.update(|window, _| super::text_field_has_focus(window)));
        let field = window.debug_bounds("field").expect("the field is drawn");
        window.simulate_click(field.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert!(window.update(|window, _| super::text_field_has_focus(window)));
    }

    struct Picker {
        picked: Option<&'static str>,
    }

    impl Render for Picker {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let options = ["a", "b"]
                .into_iter()
                .map(|name| {
                    super::option(format!("pick-{name}"), name, move |host: &mut Picker, _| {
                        host.picked = Some(name)
                    })
                    .checked(self.picked == Some(name))
                })
                .collect();
            div().size_full().child(
                div()
                    .w(gpui::px(300.0))
                    .child(super::dropdown("pick", "Pick", options, cx)),
            )
        }
    }

    #[gpui::test]
    fn a_dropdown_opens_and_runs_the_option_picked(cx: &mut TestAppContext) {
        use gpui::Modifiers;
        let (host, window) = super::test_window(cx, |_, _| Picker { picked: None });
        window.run_until_parked();
        assert!(window.debug_bounds("pick-b").is_none(), "closed at first");
        let at = window
            .debug_bounds("pick")
            .expect("the button draws")
            .center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        let row = window
            .debug_bounds("pick-b")
            .expect("a click opens the menu")
            .center();
        window.simulate_click(row, Modifiers::none());
        window.run_until_parked();
        assert_eq!(host.read_with(window, |host, _| host.picked), Some("b"));
        assert!(window.debug_bounds("pick-b").is_none(), "picking closes it");
    }

    /// The menu opens at least as wide as its button. It used to open at
    /// gpui-component's 8rem default, narrower than an Inspector-wide button.
    #[gpui::test]
    fn a_dropdown_menu_is_as_wide_as_its_button(cx: &mut TestAppContext) {
        use gpui::Modifiers;
        let (_, window) = super::test_window(cx, |_, _| Picker { picked: None });
        window.run_until_parked();
        let button = window.debug_bounds("pick").expect("the button draws");
        window.simulate_click(button.center(), Modifiers::none());
        window.run_until_parked();
        let row = window
            .debug_bounds("pick-a")
            .expect("a click opens the menu");
        assert!(
            row.size.width >= button.size.width - gpui::px(48.0),
            "row {:?} in a menu narrower than the {:?} button",
            row.size.width,
            button.size.width
        );
    }

    struct DraftHost {
        draft: std::rc::Rc<std::cell::RefCell<Option<String>>>,
        committed: Vec<String>,
    }

    impl Render for DraftHost {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let open = self.draft.borrow().clone();
            div().w(gpui::px(300.0)).children(open.map(|text| {
                super::draft_field(
                    "draft",
                    &text,
                    "",
                    &self.draft,
                    Option::as_mut,
                    |draft| draft.take().is_some(),
                    Option::take,
                    |host: &mut DraftHost, text, _| host.committed.push(text),
                    cx,
                )
            }))
        }
    }

    /// A draft opens selected, so the first key replaces what was there; Enter hands the text
    /// over once, and Escape hands over nothing.
    #[gpui::test]
    fn a_draft_field_replaces_commits_and_cancels(cx: &mut TestAppContext) {
        let draft = std::rc::Rc::new(std::cell::RefCell::new(Some("120".to_owned())));
        let shared = draft.clone();
        let (host, window) = super::test_window(cx, move |_, _| DraftHost {
            draft: shared,
            committed: Vec::new(),
        });
        window.run_until_parked();
        window.simulate_input("50");
        window.run_until_parked();
        assert_eq!(draft.borrow().as_deref(), Some("50"));
        window.simulate_keystrokes("enter");
        window.run_until_parked();
        assert_eq!(host.read_with(window, |h, _| h.committed.clone()), ["50"]);
        assert!(draft.borrow().is_none(), "Enter closes the draft");

        *draft.borrow_mut() = Some("7".to_owned());
        host.update(window, |_, cx| cx.notify());
        window.run_until_parked();
        window.simulate_keystrokes("escape");
        window.run_until_parked();
        assert!(draft.borrow().is_none(), "Escape closes the draft");
        assert_eq!(host.read_with(window, |h, _| h.committed.len()), 1);
    }
}
