use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use ardia_state::TabId;
use gpui::{
    App, Bounds, Hsla, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Window, canvas, div, prelude::*,
    relative,
};

use crate::host::UiHost;
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::media::mini_player::MediaTokens;
use crate::media::session::{
    MediaAction, VOLUME_STEP, keyed_volume, shown_volume, volume_level, volume_step,
};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{focus_ring, keyboard_focus};
use crate::scale::px;

pub const VOLUME_ROW: f32 = 20.0;
const BAR: f32 = 6.0;
const GLYPH_BOX: f32 = 14.0;
const GLYPH: f32 = 9.0;
const GAP: f32 = 6.0;

#[derive(Clone, Debug, Default)]
struct VolumeState {
    bounds: Bounds<Pixels>,
    drag: Option<f64>,
    tab: Option<TabId>,
    restore: Option<f64>,
    hovered: bool,
}

thread_local! {
    static VOLUMES: RefCell<HashMap<String, VolumeState>> = RefCell::new(HashMap::new());
}

fn state_of(key: &str) -> VolumeState {
    VOLUMES.with(|v| v.borrow().get(key).cloned().unwrap_or_default())
}

fn update(key: &str, change: impl FnOnce(&mut VolumeState)) {
    VOLUMES.with(|v| change(v.borrow_mut().entry(key.to_owned()).or_default()));
}

pub fn volume_dragging(key: &str) -> bool {
    state_of(key).drag.is_some()
}

pub fn end_drag(key: &str) {
    VOLUMES.with(|v| {
        if let Some(state) = v.borrow_mut().get_mut(key) {
            state.drag = None;
            state.tab = None;
            state.restore = None;
        }
    });
}

fn owned(key: &str, window: &str) -> bool {
    crate::window::forget::owns_after(key, "sidebar-player:", window)
}

pub(crate) fn forget_window(window: &str) {
    VOLUMES.with(|v| v.borrow_mut().retain(|key, _| !owned(key, window)));
}

#[cfg(test)]
pub(crate) fn kept_for(window: &str) -> Vec<(&'static str, usize)> {
    vec![(
        "volume::VOLUMES",
        VOLUMES.with(|v| v.borrow().keys().filter(|key| owned(key, window)).count()),
    )]
}

fn level_at(bounds: Bounds<Pixels>, x: Pixels) -> f64 {
    let width = f64::from(f32::from(bounds.size.width)).max(1.0);
    let raw = (f64::from(f32::from(x)) - f64::from(f32::from(bounds.origin.x))) / width;
    (raw.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

pub fn set_volume(
    host: &Arc<dyn UiHost>,
    tab: &TabId,
    level: f64,
    settled: bool,
    restore: Option<f64>,
) {
    let state = host.store().snapshot();
    let Some(listed) = state.tab(tab.as_str()) else {
        return;
    };
    let silenced = ardia_state::mute::silenced(&state, listed);
    let step = volume_step(level, silenced, settled, restore);
    if let Some(volume) = step.volume {
        host.media_action(tab.clone(), MediaAction::SetVolume(volume));
    }
    if let Some(mute) = step.mute {
        for action in ardia_state::mute::set_silenced(&state, listed, mute) {
            host.dispatch(action);
        }
    }
}

fn raises(key: &str) -> bool {
    matches!(key, "right" | "up" | "pageup")
}

fn unsilence(host: &Arc<dyn UiHost>, tab: &TabId) {
    let state = host.store().snapshot();
    let Some(listed) = state.tab(tab.as_str()) else {
        return;
    };
    for action in ardia_state::mute::set_silenced(&state, listed, false) {
        host.dispatch(action);
    }
}

#[derive(IntoElement)]
pub struct VolumeSlider {
    pub host: Arc<dyn UiHost>,
    pub key: String,
    pub tab: TabId,
    pub page_volume: Option<f64>,
    pub silenced: bool,
    pub enabled: bool,
    pub tokens: MediaTokens,
    pub icon: Hsla,
    pub ring: Hsla,
    pub hold: Box<dyn Fn(bool) -> bool>,
}

impl RenderOnce for VolumeSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let host = &self.host;
        let key = self.key;
        let id = gpui::ElementId::from(gpui::SharedString::from(format!("{key}:volume")));
        let focus = keyboard_focus(&id, true, window, cx);
        let focused = focus.is_focused(window);
        if (self.hold)(focused) {
            window.request_animation_frame();
        }
        let state = state_of(&key);
        let dragging_here = state.drag.is_some() && state.tab.as_ref() == Some(&self.tab);
        if state.drag.is_some() && !dragging_here {
            end_drag(&key);
        }
        let reported = shown_volume(self.page_volume, self.silenced);
        let shown = if dragging_here {
            state.drag.unwrap_or(reported)
        } else {
            reported
        };
        let percent = (shown * 100.0).round();
        let lit = dragging_here || (self.enabled && state.hovered) || focused;
        let fill = if lit {
            self.tokens.hover_fill
        } else {
            self.tokens.fill
        };
        let keys = KeyHandler {
            host: Arc::clone(host),
            tab: self.tab.clone(),
        };
        let increment = keys.clone();
        let decrement = keys.clone();
        let record = key.clone();
        let drag_key = key.clone();
        let hover_key = key.clone();
        let press_key = key;
        let press_host = Arc::clone(host);
        let press_tab = self.tab.clone();
        let commit_host = Arc::clone(host);
        let commit_tab = self.tab.clone();
        let page_volume = self.page_volume;
        let track = div()
            .debug_selector(|| "sidebar-player-volume-track".into())
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(VOLUME_ROW))
            .child(
                canvas(
                    move |bounds, _, _| update(&record, |s| s.bounds = bounds),
                    move |_, _, window, _| {
                        if state_of(&drag_key).drag.is_none() {
                            return;
                        }
                        let move_key = drag_key.clone();
                        let move_host = Arc::clone(&commit_host);
                        let move_tab = commit_tab.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                            if phase != gpui::DispatchPhase::Capture {
                                return;
                            }
                            let state = state_of(&move_key);
                            if state.drag.is_none() || state.tab.as_ref() != Some(&move_tab) {
                                return;
                            }
                            if !event.dragging() {
                                end_drag(&move_key);
                                if let Some(level) = state.drag.filter(|level| *level <= 0.0) {
                                    set_volume(&move_host, &move_tab, level, true, state.restore);
                                }
                                ardia_telemetry::counts::count("sidebar_player_volume_changes");
                                window.refresh();
                                return;
                            }
                            let level = level_at(state.bounds, event.position.x);
                            if state.drag != Some(level) {
                                update(&move_key, |s| s.drag = Some(level));
                                set_volume(&move_host, &move_tab, level, false, state.restore);
                            }
                            window.refresh();
                        });
                        let up_key = drag_key.clone();
                        let up_host = Arc::clone(&commit_host);
                        let up_tab = commit_tab.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
                            if phase != gpui::DispatchPhase::Capture {
                                return;
                            }
                            let state = state_of(&up_key);
                            if state.drag.is_none() || state.tab.as_ref() != Some(&up_tab) {
                                return;
                            }
                            let level = level_at(state.bounds, event.position.x);
                            end_drag(&up_key);
                            if level <= 0.0 || state.drag != Some(level) {
                                set_volume(&up_host, &up_tab, level, true, state.restore);
                            }
                            ardia_telemetry::counts::count("sidebar_player_volume_changes");
                            window.refresh();
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px((VOLUME_ROW - BAR) / 2.0))
                    .h(px(BAR))
                    .rounded(px(BAR / 2.0))
                    .bg(self.tokens.track)
                    .overflow_hidden()
                    .child(
                        div()
                            .debug_selector(|| "sidebar-player-volume-fill".into())
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(relative(shown as f32))
                            .rounded(px(BAR / 2.0))
                            .bg(fill),
                    ),
            );
        let glyph = |name: &'static str| {
            symbol(
                host.as_ref(),
                name,
                GLYPH,
                GLYPH_BOX,
                SymbolWeight::Regular,
                self.icon,
            )
        };
        let selector = "sidebar-player-volume";
        div()
            .id(id)
            .debug_selector(move || selector.into())
            .a11y(Role::Slider, "Volume")
            .aria_numeric_value(percent)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value_step(VOLUME_STEP * 100.0)
            .aria_value(format!("{percent}%"))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(VOLUME_ROW))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(GAP))
            .track_focus(&focus)
            .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                if keys.press(event.keystroke.key.as_str()) {
                    cx.stop_propagation();
                    window.refresh();
                }
            })
            .on_a11y_action(gpui::AccessibleAction::Increment, move |_, window, _| {
                if increment.press("right") {
                    window.refresh();
                }
            })
            .on_a11y_action(gpui::AccessibleAction::Decrement, move |_, window, _| {
                if decrement.press("left") {
                    window.refresh();
                }
            })
            .child(glyph("speaker.fill"))
            .child(track)
            .child(glyph("speaker.wave.3.fill"))
            .on_hover(move |hovered, window, _| {
                update(&hover_key, |s| s.hovered = *hovered);
                window.refresh();
            })
            .when(!self.enabled, |this| {
                this.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            })
            .when(self.enabled, |this| {
                this.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        let bounds = state_of(&press_key).bounds;
                        let level = level_at(bounds, event.position.x);
                        update(&press_key, |s| {
                            s.drag = Some(level);
                            s.tab = Some(press_tab.clone());
                            s.restore = page_volume.and_then(volume_level);
                        });
                        set_volume(&press_host, &press_tab, level, false, page_volume);
                        window.refresh();
                    })
            })
            .when(focused, |this| {
                this.child(focus_ring(self.ring, BAR, false))
            })
    }
}

#[derive(Clone)]
struct KeyHandler {
    host: Arc<dyn UiHost>,
    tab: TabId,
}

impl KeyHandler {
    fn press(&self, key: &str) -> bool {
        let silenced = {
            let state = self.host.store().snapshot();
            state
                .tab(self.tab.as_str())
                .is_some_and(|t| ardia_state::mute::silenced(&state, t))
        };
        if silenced && raises(key) {
            unsilence(&self.host, &self.tab);
            ardia_telemetry::counts::count("sidebar_player_volume_changes");
            return true;
        }
        let page_volume = self
            .host
            .media_session(&self.tab)
            .and_then(|session| session.now.volume);
        let Some(level) = keyed_volume(shown_volume(page_volume, silenced), key) else {
            return false;
        };
        set_volume(&self.host, &self.tab, level, true, None);
        ardia_telemetry::counts::count("sidebar_player_volume_changes");
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_reads_the_level_under_the_pointer_in_whole_percents() {
        let bounds = Bounds::new(
            gpui::point(gpui::px(10.0), gpui::px(0.0)),
            gpui::size(gpui::px(200.0), gpui::px(20.0)),
        );
        assert_eq!(level_at(bounds, gpui::px(0.0)), 0.0);
        assert_eq!(level_at(bounds, gpui::px(10.0)), 0.0);
        assert_eq!(level_at(bounds, gpui::px(110.0)), 0.5);
        assert_eq!(level_at(bounds, gpui::px(161.3)), 0.76);
        assert_eq!(level_at(bounds, gpui::px(400.0)), 1.0);
    }
}
